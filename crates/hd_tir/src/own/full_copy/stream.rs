//! Split a closed generated concatenation before ordinary inlining (#2998).
//! The caller certifies helper semantics; spelling and declaration IDs are
//! deliberately absent. Release-only: total-width arithmetic may disappear.
//! Plans cover disjoint straight-line intervals; uses are indexed once and
//! all changes are spliced once. Cost O(rows + operand words + emitted rows).
use crate::ir::{
    Body, LocalStores, NONE, PlaceRoot, PrimOp, Proj, Providers, Ref, Tag, Topology, local_flags,
};
use crate::ir::{local_words, u32_of};
use crate::own::{BatchInsert, edit_batch, operands};
use hd_base::HashSet;
use hd_types::{Prim, Ty};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Piece {
    Other = 0,
    Empty,
    Finish,
    TextWidth,
    Allocate,
    Address,
    Text,
    Scalar,
    Width,
}
impl Piece {
    #[must_use]
    pub fn is_valid(word: u32) -> bool {
        word <= Self::Width as u32
    }
}

struct Plan {
    consumer: usize,
    allocation: usize,
    address: usize,
    writes: Vec<usize>,
    widths: Vec<u32>,
    forwarding: Vec<Option<BuilderCalls>>,
    anchors: Vec<usize>,
    cleanup: Vec<usize>,
}
#[derive(Clone)]
struct BuilderCalls {
    calls: Arc<[(usize, usize)]>,
    local: usize,
    cleanup: Arc<[usize]>,
}
fn row(word: u32, n: usize) -> Option<usize> {
    Ref(word).as_inst().map(|i| i.0 as usize).filter(|&i| i < n)
}
fn number(b: &Body, word: u32) -> Option<u64> {
    if word & Ref::CONST_BIT == 0 {
        return None;
    }
    let &(ty, bits) = b.consts.get((word & !Ref::CONST_BIT) as usize)?;
    (ty == Ty::prim(Prim::Usize)).then_some(bits)
}
fn text_width(b: &Body, kinds: &[Piece], text: u32, width: u32) -> bool {
    if let Some(i) = row(width, b.len()) {
        return kinds[i] == Piece::TextWidth && b.call_args(i) == [text];
    }
    if text & Ref::CONST_BIT == 0 {
        return false;
    }
    let Some(&(ty, bits)) = b.consts.get((text & !Ref::CONST_BIT) as usize) else {
        return false;
    };
    ty == Ty::STRING
        && usize::try_from(bits)
            .ok()
            .and_then(|index| b.strings.get(index))
            .is_some_and(|s| number(b, width) == Some(s.len() as u64))
}
fn increment(b: &Body, sum: u32, offset: u32) -> Option<u32> {
    let i = row(sum, b.len())?;
    if b.tags[i] != Tag::Prim || b.data[i][0] != PrimOp::Add as u32 {
        return None;
    }
    let &[a, width] = b.record(b.data[i][1]) else {
        return None;
    };
    if a == offset {
        Some(width)
    } else if width == offset {
        Some(a)
    } else {
        None
    }
}
fn append_record(b: &mut Body, words: &[u32]) -> u32 {
    let at = u32_of(b.extra.len());
    b.extra.push(u32_of(words.len()));
    b.extra.extend_from_slice(words);
    at
}
#[allow(clippy::too_many_arguments)]
fn insert_call(
    b: &mut Body,
    inserts: &mut Vec<BatchInsert>,
    topo: &Topology,
    consumer: usize,
    original: usize,
    args: &[u32],
    n: usize,
) -> u32 {
    let record = b.record(b.data[original][1]);
    let footer = record[record.len() - 3..].to_vec();
    let mut words = args.to_vec();
    words.extend(footer);
    let at = append_record(b, &words);
    let value = u32_of(n + inserts.len());
    inserts.push(BatchInsert {
        block: topo.blk[consumer],
        pos: topo.pos[consumer],
        tag: Tag::Call,
        data: [b.data[original][0], at],
        ty: b.ty[original],
        syn: b.syn[original],
    });
    value
}

#[allow(clippy::too_many_arguments)]
fn certify_builder(
    b: &Body,
    topo: &Topology,
    kinds: &[Piece],
    uses: &[Vec<usize>],
    local_uses: &[Vec<usize>],
    stores: &LocalStores,
    finish: usize,
    local: usize,
    writer: &impl Fn(usize, usize) -> bool,
) -> Option<BuilderCalls> {
    if b.local_flags[local] & local_flags::PARAM != 0 {
        return None;
    }
    let &[(store, value)] = &stores[local] else {
        return None;
    };
    let record = row(value, b.len())?;
    if b.tags[record] != Tag::NewStruct || uses[record] != [store as usize] {
        return None;
    }
    // The caller's generated Empty contract includes exactly this sole-field
    // wrapper. Arbitrary aggregates merely containing an empty buffer do not
    // establish empty builder state.
    let &[empty] = b.record(b.data[record][1]) else {
        return None;
    };
    let empty = row(empty, b.len())?;
    if kinds[empty] != Piece::Empty || uses[empty] != [record] {
        return None;
    }
    let block = topo.blk[finish];
    if block == NONE || topo.blk[store as usize] != block {
        return None;
    }
    let mut calls = Vec::new();
    let mut cleanup = vec![empty, record, store as usize, finish];
    for &user in &local_uses[local] {
        if user == store as usize {
            continue;
        }
        if b.tags[user] != Tag::Ref || topo.blk[user] != block {
            return None;
        }
        let place = b.decode_place(b.data[user][0])?;
        if !place.proj.is_empty() {
            return None;
        }
        cleanup.push(user);
        let &[call] = uses[user].as_slice() else {
            return None;
        };
        if call == finish {
            continue;
        }
        if b.tags[call] != Tag::Call
            || b.ty[call] != Ty::VOID
            || !uses[call].is_empty()
            || topo.blk[call] != block
            || topo.pos[call] <= topo.pos[store as usize]
            || topo.pos[call] >= topo.pos[finish]
        {
            return None;
        }
        let mut arguments = b
            .call_args(call)
            .iter()
            .enumerate()
            .filter(|&(_, &arg)| arg == u32_of(user));
        let (argument, _) = arguments.next()?;
        if arguments.next().is_some() || !writer(call, argument) {
            return None;
        }
        calls.push((call, argument));
    }
    // Ref rows and call rows are in checked-body evaluation order. Require
    // that their actual block positions agree, rather than sort or assume it.
    if calls.is_empty()
        || !calls
            .windows(2)
            .all(|pair| topo.pos[pair[0].0] < topo.pos[pair[1].0])
    {
        return None;
    }
    Some(BuilderCalls {
        calls: calls.into(),
        local,
        cleanup: cleanup.into(),
    })
}

#[allow(clippy::too_many_arguments)]
fn safe_forwarding(
    b: &Body,
    topo: &Topology,
    kinds: &[Piece],
    uses: &[Vec<usize>],
    source: &[Option<usize>],
    plain_input: &impl Fn(Ty) -> bool,
    writes: &[usize],
    custom: &[Option<BuilderCalls>],
    anchors: &[usize],
    consumer: usize,
    allocation: usize,
) -> Option<Vec<usize>> {
    let n = b.len();
    let receiver = row(b.call_args(consumer)[0], n)?;
    let destination = source[receiver]?;
    let block = topo.blk[consumer];
    let mut is_writer = HashSet::default();
    let mut local = HashSet::default();
    let mut changed = HashSet::default();
    let mut work = Vec::new();
    let mut previous = None;
    for (&write, custom) in writes.iter().zip(custom) {
        if let Some(custom) = custom {
            local.insert(custom.local);
            for &(call, argument) in custom.calls.iter() {
                if is_writer.contains(&call) || previous.is_some_and(|at| topo.pos[call] <= at) {
                    return None;
                }
                if b.value_ty(b.call_args(call)[argument]) != b.value_ty(b.call_args(consumer)[0]) {
                    return None;
                }
                is_writer.insert(call);
                previous = Some(topo.pos[call]);
                for (k, &arg) in b.call_args(call).iter().enumerate() {
                    if k != argument {
                        let scalar = b.value_ty(arg).is_some_and(|ty| {
                            Prim::ALL
                                .get(ty.0 as usize)
                                .is_some_and(|p| *p != Prim::String)
                        });
                        let disjoint = row(arg, n)
                            .and_then(|i| source[i])
                            .is_some_and(|root| root != destination)
                            && b.value_ty(arg).is_some_and(plain_input);
                        if !scalar && !disjoint {
                            return None;
                        }
                    }
                }
            }
            let text = row(b.call_args(write)[2], n)?;
            if changed.insert(text) {
                work.push(text);
            }
        }
    }
    let removed_write: HashSet<_> = writes.iter().copied().collect();
    // Changed empty finish values may feed only dead interpolation offsets
    // and widths. No return, observation, other allocation or second append.
    while let Some(i) = work.pop() {
        for &user in &uses[i] {
            if removed_write.contains(&user) || user == allocation {
                continue;
            }
            if topo.blk[user] != block
                || topo.pos[user] >= topo.pos[consumer]
                || !(kinds[user] == Piece::TextWidth
                    || b.tags[user] == Tag::Prim && b.data[user][0] == PrimOp::Add as u32)
            {
                return None;
            }
            if changed.insert(user) {
                work.push(user);
            }
        }
    }
    let first = custom
        .iter()
        .flatten()
        .map(|c| topo.pos[c.calls[0].0])
        .min()?;
    if topo.blk[receiver] != block || topo.pos[receiver] >= first {
        return None;
    }
    for ((&write, &anchor), custom) in writes.iter().zip(anchors).zip(custom) {
        if topo.blk[anchor] != block {
            return None;
        }
        // Values and scalar widths must already exist at the insertion site.
        if custom.is_none() {
            for &arg in &b.call_args(write)[2..] {
                if row(arg, n).is_some_and(|i| {
                    topo.blk[i] != block || topo.pos[i] >= topo.pos[anchor] || changed.contains(&i)
                }) {
                    return None;
                }
            }
        }
    }
    let statements = b.record(b.data[block as usize][0]);
    for &word in &statements[first as usize..topo.pos[consumer] as usize] {
        let i = word as usize;
        match b.tags[i] {
            Tag::Call if is_writer.contains(&i) || kinds[i] != Piece::Other => {}
            Tag::Prim if matches!(b.data[i][0], x if x == PrimOp::Add as u32 || x == PrimOp::Sub as u32 || x == PrimOp::Mul as u32 || x == PrimOp::Conv as u32) =>
                {}
            Tag::NewStruct => {}
            Tag::Store => {
                let place = b.decode_place(b.data[i][0])?;
                if !matches!(place.root, PlaceRoot::Local(l) if place.proj.is_empty() && local.contains(&l.idx()))
                {
                    return None;
                }
            }
            Tag::Read | Tag::Ref => {
                let place = b.decode_place(b.data[i][0])?;
                let scratch = matches!(place.root, PlaceRoot::Local(l) if local.contains(&l.idx()) && place.proj.is_empty());
                if !scratch && source[i].is_none_or(|l| l == destination) {
                    return None;
                }
            }
            _ => return None,
        }
    }
    let mut cleanup: Vec<_> = changed.into_iter().collect();
    for builder in custom.iter().flatten() {
        cleanup.extend(builder.cleanup.iter().copied());
    }
    Some(cleanup)
}

// Distinct formal loans exclude aliases only for their inline storage.
// An additional dereference could follow a shared owner in either record.
fn inline_path(steps: &[Proj]) -> bool {
    let fields = steps.strip_prefix(&[Proj::Deref]).unwrap_or(steps);
    fields
        .iter()
        .all(|p| matches!(p, Proj::Field(_) | Proj::Variant(_)))
}

/// `piece` identifies compiler-generated helper roles in the unmodified body.
/// `append` certifies an ordinary byte append; `forwards` certifies an argument
/// is append-only. Formal roots must be local loans. Other writer inputs
/// need a plain payload without embedded loans, owners or destructors.
///
/// # Errors
/// The common batch splicer reports malformed TIR.
pub fn stream(
    b: &mut Body,
    piece: impl Fn(usize) -> Piece,
    append: impl Fn(usize) -> bool,
    forwards: impl Fn(usize, usize) -> bool,
    local_loan: impl Fn(Ty) -> bool,
    plain_input: impl Fn(Ty) -> bool,
) -> Result<bool, String> {
    let n = b.len();
    let kinds: Vec<_> = (0..n).map(&piece).collect();
    let topo = Topology::new(b);
    let mut uses = vec![Vec::new(); n];
    let mut ops = Vec::new();
    for i in 0..n {
        operands(b, i, &mut ops);
        for op in &ops {
            uses[op.value as usize].push(i);
        }
    }
    let stores = LocalStores::new(b);
    let mut local_uses = vec![Vec::new(); b.local_ty.len()];
    let mut source = vec![None; n];
    let mut captured = vec![false; b.local_ty.len()];
    for l in &b.cap_local {
        captured[l.idx()] = true;
    }
    for i in 0..n {
        local_words(b, i, &mut |local| local_uses[local as usize].push(i));
        if matches!(b.tags[i], Tag::Read | Tag::Ref)
            && let Some(place) = b.decode_place(b.data[i][0])
            && inline_path(&place.proj)
        {
            source[i] = match place.root {
                PlaceRoot::Local(local)
                    if b.local_flags[local.idx()] & local_flags::PARAM != 0
                        && !captured[local.idx()]
                        && stores[local.idx()].is_empty()
                        && local_loan(b.local_ty[local.idx()]) =>
                {
                    Some(local.idx())
                }
                PlaceRoot::Value(value) => row(value.0, n)
                    .filter(|&at| b.tags[at] == Tag::Ref)
                    .and_then(|at| source[at]),
                _ => None,
            };
        }
    }
    let mut builders = vec![None; n];
    // ref_reads marks even an ordinary mutable loan CAPTURED. Actual
    // closure captures live in cap_local. Exclude those up front and
    // prove every explicit reference through its single consumer.
    let mut inspected = captured;
    for finish in 0..n {
        if kinds[finish] != Piece::Finish {
            continue;
        }
        let Some((&receiver, [])) = b.call_args(finish).split_first() else {
            continue;
        };
        let Some(reference) = row(receiver, n) else {
            continue;
        };
        if b.tags[reference] != Tag::Ref {
            continue;
        }
        let Some(place) = b.decode_place(b.data[reference][0]) else {
            continue;
        };
        let PlaceRoot::Local(local) = place.root else {
            continue;
        };
        let local = local.idx();
        if !place.proj.is_empty() || inspected[local] {
            continue;
        }
        inspected[local] = true;
        builders[finish] = certify_builder(
            b,
            &topo,
            &kinds,
            &uses,
            &local_uses,
            &stores,
            finish,
            local,
            &forwards,
        );
    }
    let mut plans = Vec::new();
    let mut claimed = vec![false; n];
    let mut examined = vec![false; n];
    for consumer in 0..n {
        if b.tags[consumer] != Tag::Call
            || b.ty[consumer] != Ty::VOID
            || !uses[consumer].is_empty()
            || !append(consumer)
            || !matches!(b.call_providers(consumer), Providers::None)
        {
            continue;
        }
        let &[_, text] = b.call_args(consumer) else {
            continue;
        };
        let Some(allocation) = row(text, n) else {
            continue;
        };
        if kinds[allocation] != Piece::Allocate
            || !matches!(b.call_providers(allocation), Providers::None)
            || claimed[allocation]
            || topo.blk[consumer] == NONE
            || topo.blk[allocation] != topo.blk[consumer]
        {
            continue;
        }
        // Even a rejected allocation is inspected once when many consumers
        // observe it. Otherwise its use list could be rescanned quadratically.
        claimed[allocation] = true;
        let mut address = None;
        let mut valid = true;
        for &user in &uses[allocation] {
            if user == consumer {
                continue;
            }
            if kinds[user] == Piece::Address
                && b.call_args(user) == [text]
                && address.replace(user).is_none()
            {
                continue;
            }
            valid = false;
        }
        let Some(address) = address else {
            continue;
        };
        if !valid
            || topo.blk[address] != topo.blk[consumer]
            || !matches!(b.call_providers(address), Providers::None)
        {
            continue;
        }
        let block = topo.blk[consumer] as usize;
        let statements = b.record(b.data[block][0]);
        let start = topo.pos[address] as usize;
        let end = topo.pos[consumer] as usize;
        if start >= end {
            continue;
        }
        let mut writes = Vec::new();
        for &statement in &statements[start + 1..end] {
            let i = statement as usize;
            if matches!(
                (kinds[i], b.call_args(i).len()),
                (Piece::Text, 3) | (Piece::Scalar, 4)
            ) && b.call_args(i).first() == Some(&u32_of(address))
                && matches!(b.call_providers(i), Providers::None)
            {
                writes.push(i);
            } else {
                valid = false;
                break;
            }
        }
        if !valid || writes.is_empty() || uses[address].len() != writes.len() {
            continue;
        }
        let [total] = *b.call_args(allocation) else {
            continue;
        };
        if number(b, b.call_args(writes[0])[1]) != Some(0) {
            continue;
        }
        let mut widths = Vec::with_capacity(writes.len());
        for (at, &write) in writes.iter().enumerate() {
            let args = b.call_args(write);
            let sum = writes
                .get(at + 1)
                .map_or(total, |&next| b.call_args(next)[1]);
            let Some(width) = increment(b, sum, args[1]) else {
                valid = false;
                break;
            };
            widths.push(width);
            valid &= match (kinds[write], args) {
                (Piece::Text, &[_, _, value]) => text_width(b, &kinds, value, width),
                (Piece::Scalar, &[_, _, _, supplied]) => supplied == width,
                _ => false,
            };
        }
        if !valid {
            continue;
        }
        let forwarding: Vec<_> = writes
            .iter()
            .map(|&write| {
                (kinds[write] == Piece::Text)
                    .then(|| row(b.call_args(write)[2], n).and_then(|i| builders[i].clone()))
                    .flatten()
            })
            .collect();
        let mut anchors = vec![consumer; writes.len()];
        // Flush each prefix immediately before the following custom writer;
        // never move that writer across an argument evaluation or another call.
        let mut anchor = consumer;
        for at in (0..writes.len()).rev() {
            if let Some(custom) = &forwarding[at] {
                anchor = custom.calls[0].0;
            }
            anchors[at] = anchor;
        }
        // Positions index one block's statement list. A conditional consumer
        // cannot redirect an unconditional writer in an enclosing block.
        if !forwarding.iter().flatten().all(|builder| {
            let first = builder.calls[0].0;
            topo.blk[first] == topo.blk[consumer] && topo.pos[first] < topo.pos[consumer]
        }) {
            continue;
        }
        // Expanded forwarding intervals are examined at most once, even
        // when rejected candidates share a producer or width expression.
        let fresh_interval = forwarding
            .iter()
            .flatten()
            .map(|c| topo.pos[c.calls[0].0] as usize)
            .min()
            .is_none_or(|first| {
                for &statement in &statements[first..end] {
                    let at = statement as usize;
                    if examined[at] {
                        return false;
                    }
                    examined[at] = true;
                }
                true
            });
        let cleanup = if forwarding.iter().any(Option::is_some) && fresh_interval {
            safe_forwarding(
                b,
                &topo,
                &kinds,
                &uses,
                &source,
                &plain_input,
                &writes,
                &forwarding,
                &anchors,
                consumer,
                allocation,
            )
        } else {
            None
        };
        // Ordinary post-inline full-copy motion already handles a closed
        // scalar/text producer. Do not add reservations unless a custom
        // builder is actually removed by this transformation.
        let Some(cleanup) = cleanup else {
            continue;
        };
        plans.push(Plan {
            consumer,
            allocation,
            address,
            writes,
            widths,
            forwarding,
            anchors,
            cleanup,
        });
    }
    if plans.is_empty() {
        return Ok(false);
    }
    let zero = b
        .consts
        .iter()
        .position(|&(ty, bits)| ty == Ty::prim(Prim::Usize) && bits == 0)
        .map(|i| Ref::CONST_BIT | u32_of(i));
    let Some(zero) = zero else {
        return Ok(false);
    };
    let mut inserts = Vec::new();
    let mut removed = Vec::new();
    for plan in plans {
        let receiver = b.call_args(plan.consumer)[0];
        removed.extend(plan.cleanup.into_iter().map(u32_of));
        let mut at = 0;
        while at < plan.writes.len() {
            if let Some(custom) = &plan.forwarding[at] {
                for &(call, argument) in custom.calls.iter() {
                    let mut arguments = b.call_args(call).to_vec();
                    arguments[argument] = receiver;
                    insert_call(b, &mut inserts, &topo, call, call, &arguments, n);
                    removed.push(u32_of(call));
                }
                removed.push(u32_of(plan.writes[at]));
                at += 1;
                continue;
            }
            let start = at;
            // Dynamic text is already materialized and can append directly;
            // scalar and literal neighbours share one sized producer instead.
            while at < plan.writes.len()
                && plan.forwarding[at].is_none()
                && (kinds[plan.writes[at]] == Piece::Scalar
                    || b.call_args(plan.writes[at])[2] & Ref::CONST_BIT != 0)
            {
                at += 1;
            }
            if at == start {
                at += 1;
            }
            let run = &plan.writes[start..at];
            let anchor = plan.anchors[start];
            if run.len() == 1 && kinds[run[0]] == Piece::Text {
                let text = b.call_args(run[0])[2];
                insert_call(
                    b,
                    &mut inserts,
                    &topo,
                    anchor,
                    plan.consumer,
                    &[receiver, text],
                    n,
                );
            } else {
                let mut offsets = Vec::with_capacity(run.len());
                let mut total = zero;
                for (index, &width) in plan.widths[start..at].iter().enumerate() {
                    offsets.push(total);
                    if index == 0 {
                        total = width;
                    } else {
                        let args = append_record(b, &[total, width]);
                        total = u32_of(n + inserts.len());
                        inserts.push(BatchInsert {
                            block: topo.blk[anchor],
                            pos: topo.pos[anchor],
                            tag: Tag::Prim,
                            data: [PrimOp::Add as u32, args],
                            ty: Ty::prim(Prim::Usize),
                            syn: b.syn[plan.allocation],
                        });
                    }
                }
                let value =
                    insert_call(b, &mut inserts, &topo, anchor, plan.allocation, &[total], n);
                let address =
                    insert_call(b, &mut inserts, &topo, anchor, plan.address, &[value], n);
                for (&write, offset) in run.iter().zip(offsets) {
                    let mut args = b.call_args(write).to_vec();
                    args[0] = address;
                    args[1] = offset;
                    insert_call(b, &mut inserts, &topo, anchor, write, &args, n);
                }
                insert_call(
                    b,
                    &mut inserts,
                    &topo,
                    anchor,
                    plan.consumer,
                    &[receiver, value],
                    n,
                );
            }
            removed.extend(run.iter().map(|&write| u32_of(write)));
        }
        removed.extend([
            u32_of(plan.consumer),
            u32_of(plan.allocation),
            u32_of(plan.address),
        ]);
    }
    let mut seen = HashSet::default();
    removed.retain(|i| seen.insert(*i));
    edit_batch(b, &topo, &inserts, &removed)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{BodyKind, Callee, Providers, TirBuilder};
    use hd_base::{DefId, NodeIdx};
    use hd_types::TyList;

    #[test]
    fn disjoint_formals_do_not_prove_separate_boxed_fields() {
        use Proj::{Deref, Field, Variant};
        assert!(inline_path(&[Deref, Field(1), Variant(2), Field(0)]));
        assert!(!inline_path(&[Deref, Field(0), Deref, Field(1)]));
        assert!(!inline_path(&[Field(0), Deref]));
    }

    fn call(b: &mut TirBuilder, role: Piece, args: &[Ref], ty: Ty) -> Ref {
        b.call(
            &Callee::Item {
                def: DefId::from_raw(role as u32),
                targs: TyList::EMPTY,
            },
            args,
            Providers::None,
            ty,
            NodeIdx::NONE,
        )
    }
    fn sample(external_use: bool) -> Body {
        let mut b = TirBuilder::new(DefId::from_raw(90), BodyKind::Fn);
        let root = b.open_block();
        let u = Ty::prim(Prim::Usize);
        let zero = b.const_value(u, 0);
        let width = b.const_value(u, 3);
        let value = b.const_value(Ty::prim(Prim::U64), 123);
        let next = b.prim(PrimOp::Add as u32, &[zero, width], u, NodeIdx::NONE);
        let total = b.prim(PrimOp::Add as u32, &[next, width], u, NodeIdx::NONE);
        let text = call(&mut b, Piece::Allocate, &[total], Ty::STRING);
        let address = call(&mut b, Piece::Address, &[text], u);
        call(
            &mut b,
            Piece::Scalar,
            &[address, zero, value, width],
            Ty::VOID,
        );
        call(
            &mut b,
            Piece::Scalar,
            &[address, next, value, width],
            Ty::VOID,
        );
        call(&mut b, Piece::Other, &[zero, text], Ty::VOID);
        if external_use {
            call(&mut b, Piece::Other, &[text], Ty::VOID);
        }
        let root = b.close_block(root, None, Ty::VOID, NodeIdx::NONE);
        b.finish(root, &[]).unwrap()
    }
    fn direct(body: &Body, i: usize) -> Option<Callee> {
        (body.tags[i] == Tag::Call)
            .then(|| body.callee(i))
            .flatten()
    }

    fn roles(b: &Body) -> Vec<Piece> {
        (0..b.len())
            .map(|i| match direct(b, i) {
                Some(Callee::Item { def, .. })
                    if def == DefId::from_raw(Piece::Allocate as u32) =>
                {
                    Piece::Allocate
                }
                Some(Callee::Item { def, .. }) if def == DefId::from_raw(Piece::Address as u32) => {
                    Piece::Address
                }
                Some(Callee::Item { def, .. }) if def == DefId::from_raw(Piece::Scalar as u32) => {
                    Piece::Scalar
                }
                _ => Piece::Other,
            })
            .collect()
    }
    #[test]
    fn purely_scalar_producer_is_left_for_postinline_motion() {
        let mut body = sample(false);
        let pieces = roles(&body);
        let data = body.data.clone();
        let extra = body.extra.clone();
        assert!(
            !stream(
                &mut body,
                |i| pieces[i],
                |i| pieces[i] == Piece::Other,
                |_, _| false,
                |_| true,
                |_| false,
            )
            .unwrap()
        );
        assert_eq!(body.data, data);
        assert_eq!(body.extra, extra);
    }
    #[test]
    fn external_allocation_observation_leaves_source_unchanged() {
        let mut body = sample(true);
        let pieces = roles(&body);
        let tags = body.tags.clone();
        let data = body.data.clone();
        assert!(
            !stream(
                &mut body,
                |i| pieces[i],
                |i| pieces[i] == Piece::Other,
                |_, _| false,
                |_| true,
                |_| false,
            )
            .unwrap()
        );
        assert_eq!(body.tags, tags);
        assert_eq!(body.data, data);
    }
    fn custom_sample(
        observe: bool,
        wrong_receiver: bool,
        conditional: bool,
    ) -> (Body, Vec<Piece>, usize, usize) {
        use crate::ir::{Place, ReadMode, local_flags, ref_word};
        use hd_base::Symbol;
        use hd_types::{AdtId, InternPool, TyData};
        let pool = InternPool::new();
        let buffer_ty = pool.intern_ty(&TyData::Adt(
            AdtId::Declared(DefId::from_raw(91)),
            TyList::EMPTY,
        ));
        let builder_ty = pool.intern_ty(&TyData::Adt(
            AdtId::Declared(DefId::from_raw(92)),
            TyList::EMPTY,
        ));
        let other_ty = pool.intern_ty(&TyData::Adt(
            AdtId::Declared(DefId::from_raw(93)),
            TyList::EMPTY,
        ));
        let reference_ty = pool.reference(builder_ty, true, false);
        let destination_ty = if wrong_receiver {
            pool.reference(other_ty, true, false)
        } else {
            reference_ty
        };
        let mut b = TirBuilder::new(DefId::from_raw(99), BodyKind::Fn);
        let root = b.open_block();
        let destination = b.local(
            destination_ty,
            Symbol::NONE,
            local_flags::PARAM | local_flags::READ,
            NodeIdx::NONE,
        );
        let receiver = b.get(destination, ReadMode::Borrow, destination_ty, NodeIdx::NONE);
        let u = Ty::prim(Prim::Usize);
        let zero = b.const_value(u, 0);
        let width = b.const_value(u, 3);
        let value = b.const_value(Ty::prim(Prim::U64), 123);
        let separator = b.const_str(":");
        let suffix = b.const_str(".");
        let one = b.const_value(u, 1);
        let empty = call(&mut b, Piece::Empty, &[], buffer_ty);
        let fields = b.refs_record(&[empty]);
        let made = b.emit(Tag::NewStruct, NONE, fields, builder_ty, NodeIdx::NONE);
        let local = b.local(
            builder_ty,
            Symbol::NONE,
            local_flags::READ
                | local_flags::ASSIGNED
                | local_flags::CAPTURED
                | local_flags::CAPTURED_ASSIGNED,
            NodeIdx::NONE,
        );
        b.set(local, made, NodeIdx::NONE);
        let place = b.place(&Place::local(local));
        let lend = b.emit(
            Tag::Ref,
            place,
            ref_word::LOCAL | ref_word::MUT,
            reference_ty,
            NodeIdx::NONE,
        );
        let writer = b.call(
            &Callee::Item {
                def: DefId::from_raw(80),
                targs: TyList::EMPTY,
            },
            &[value, lend],
            Providers::None,
            Ty::VOID,
            NodeIdx::NONE,
        );
        if observe {
            let lend = b.emit(
                Tag::Ref,
                place,
                ref_word::LOCAL | ref_word::MUT,
                reference_ty,
                NodeIdx::NONE,
            );
            b.call(
                &Callee::Item {
                    def: DefId::from_raw(81),
                    targs: TyList::EMPTY,
                },
                &[lend],
                Providers::None,
                u,
                NodeIdx::NONE,
            );
        }
        let lend = b.emit(
            Tag::Ref,
            place,
            ref_word::LOCAL | ref_word::MUT,
            reference_ty,
            NodeIdx::NONE,
        );
        let text = call(&mut b, Piece::Finish, &[lend], Ty::STRING);
        let branch = conditional.then(|| b.open_block());
        let length = call(&mut b, Piece::TextWidth, &[text], u);
        let literal_at = b.prim(PrimOp::Add as u32, &[zero, width], u, NodeIdx::NONE);
        let scalar_at = b.prim(PrimOp::Add as u32, &[literal_at, one], u, NodeIdx::NONE);
        let offset = b.prim(PrimOp::Add as u32, &[scalar_at, width], u, NodeIdx::NONE);
        let suffix_at = b.prim(PrimOp::Add as u32, &[offset, length], u, NodeIdx::NONE);
        let total = b.prim(PrimOp::Add as u32, &[suffix_at, one], u, NodeIdx::NONE);
        let allocation = call(&mut b, Piece::Allocate, &[total], Ty::STRING);
        let address = call(&mut b, Piece::Address, &[allocation], u);
        call(
            &mut b,
            Piece::Scalar,
            &[address, zero, value, width],
            Ty::VOID,
        );
        call(
            &mut b,
            Piece::Text,
            &[address, literal_at, separator],
            Ty::VOID,
        );
        call(
            &mut b,
            Piece::Scalar,
            &[address, scalar_at, value, width],
            Ty::VOID,
        );
        call(&mut b, Piece::Text, &[address, offset, text], Ty::VOID);
        call(&mut b, Piece::Text, &[address, suffix_at, suffix], Ty::VOID);
        let consumer = call(&mut b, Piece::Other, &[receiver, allocation], Ty::VOID);
        if let Some(mark) = branch {
            let yes = b.close_block(mark, None, Ty::VOID, NodeIdx::NONE);
            let arms = b.refs_record(&[yes, Ref(NONE)]);
            let condition = b.const_value(Ty::BOOL, 1);
            b.emit(Tag::If, condition.0, arms, Ty::VOID, NodeIdx::NONE);
        }
        let root = b.close_block(root, None, Ty::VOID, NodeIdx::NONE);
        let body = b.finish(root, &[]).unwrap();
        let pieces = (0..body.len())
            .map(|i| match direct(&body, i) {
                Some(Callee::Item { def, .. }) => [
                    Piece::Other,
                    Piece::Empty,
                    Piece::Finish,
                    Piece::TextWidth,
                    Piece::Allocate,
                    Piece::Address,
                    Piece::Text,
                    Piece::Scalar,
                    Piece::Width,
                ]
                .into_iter()
                .find(|&p| def == DefId::from_raw(p as u32))
                .unwrap_or(Piece::Other),
                _ => Piece::Other,
            })
            .collect();
        (body, pieces, writer.0 as usize, consumer.0 as usize)
    }
    fn known(body: &Body, values: &[Option<u64>], word: u32) -> Option<u64> {
        number(body, word).or_else(|| row(word, body.len()).and_then(|at| values[at]))
    }
    #[test]
    fn custom_writer_is_retargeted_in_place_after_its_prefix() {
        let (mut body, pieces, writer, consumer) = custom_sample(false, false, false);
        assert!(
            stream(
                &mut body,
                |i| pieces[i],
                |i| i == consumer,
                |i, arg| i == writer && arg == 1,
                |_| true,
                |_| false,
            )
            .unwrap()
        );
        let writer = (0..body.len()).find(|&i| matches!(direct(&body, i), Some(Callee::Item { def, .. }) if def == DefId::from_raw(80))).unwrap();
        let receiver = body.call_args(writer)[1];
        assert!(matches!(
            body.tags[row(receiver, body.len()).unwrap()],
            Tag::Read
        ));
        let topo = Topology::new(&body);
        let append = (0..body.len()).find(|&i| matches!(direct(&body, i), Some(Callee::Item { def, .. }) if def == DefId::from_raw(0))).unwrap();
        assert!(topo.pos[append] < topo.pos[writer]);
        assert!(!(0..body.len()).any(|i| matches!(direct(&body, i), Some(Callee::Item { def, .. }) if def == DefId::from_raw(Piece::Empty as u32) || def == DefId::from_raw(Piece::Finish as u32))));
        // Three adjacent scalar/literal writes share one reservation;
        // the single trailing literal appends directly after the callback.
        let mut values = vec![None; body.len()];
        let mut allocations = Vec::new();
        let mut appends = Vec::new();
        let mut scalar_offsets = Vec::new();
        let mut text_offsets = Vec::new();
        for i in 0..body.len() {
            if body.tags[i] == Tag::Prim && body.data[i][0] == PrimOp::Add as u32 {
                let &[a, b] = body.record(body.data[i][1]) else {
                    panic!("add operands");
                };
                values[i] = known(&body, &values, a)
                    .zip(known(&body, &values, b))
                    .map(|(a, b)| a + b);
            }
            if let Some(Callee::Item { def, .. }) = direct(&body, i) {
                if def == DefId::from_raw(Piece::Allocate as u32) {
                    allocations.push(known(&body, &values, body.call_args(i)[0]));
                }
                if def == DefId::from_raw(0) {
                    appends.push(i);
                }
                if def == DefId::from_raw(Piece::Scalar as u32) {
                    scalar_offsets.push(known(&body, &values, body.call_args(i)[1]));
                }
                if def == DefId::from_raw(Piece::Text as u32) {
                    text_offsets.push(known(&body, &values, body.call_args(i)[1]));
                }
            }
        }
        assert_eq!(allocations, [Some(7)]);
        assert_eq!(scalar_offsets, [Some(0), Some(4)]);
        assert_eq!(text_offsets, [Some(3)]);
        assert_eq!(appends.len(), 2);
        assert!(topo.pos[appends[0]] < topo.pos[writer]);
        assert!(topo.pos[writer] < topo.pos[appends[1]]);
    }
    #[test]
    fn a_used_consumer_result_survives_even_with_an_append_summary() {
        for result in [Ty::VOID, Ty::I32] {
            let (mut body, pieces, writer, consumer) = custom_sample(false, false, false);
            let root = body.sub_root[0] as usize;
            body.ty[consumer] = result;
            body.ty[root] = result;
            body.data[root][1] = u32_of(consumer);
            let data = body.data.clone();
            assert!(
                !stream(
                    &mut body,
                    |i| pieces[i],
                    |i| i == consumer,
                    |i, arg| i == writer && arg == 1,
                    |_| true,
                    |_| false,
                )
                .unwrap()
            );
            assert_eq!(body.data, data);
        }
    }
    #[test]
    fn observation_different_receiver_or_conditional_consumer_prevents_forwarding() {
        for (observe, wrong_receiver, conditional) in [
            (true, false, false),
            (false, true, false),
            (false, false, true),
        ] {
            let (mut body, pieces, writer, consumer) =
                custom_sample(observe, wrong_receiver, conditional);
            let data = body.data.clone();
            let extra = body.extra.clone();
            assert!(
                !stream(
                    &mut body,
                    |i| pieces[i],
                    |i| i == consumer,
                    |i, arg| i == writer && arg == 1,
                    |_| true,
                    |_| false,
                )
                .unwrap()
            );
            assert_eq!(body.data, data);
            assert_eq!(body.extra, extra);
            assert!((0..body.len()).any(|i| matches!(direct(&body, i), Some(Callee::Item { def, .. }) if def == DefId::from_raw(Piece::Finish as u32))));
            let writer = (0..body.len()).find(|&i| matches!(direct(&body, i), Some(Callee::Item { def, .. }) if def == DefId::from_raw(80))).unwrap();
            assert_eq!(
                body.tags[row(body.call_args(writer)[1], body.len()).unwrap()],
                Tag::Ref
            );
        }
    }
}
