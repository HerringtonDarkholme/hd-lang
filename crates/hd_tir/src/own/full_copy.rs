//! Find full copies from a fresh allocation before ownership elaboration.
//! Like LLVM `MemCpyOpt`'s `performCallSlotOptzn`, require the original base
//! and the full extent. Here both are dynamic values, often transported
//! through inlined scope results and parameter locals. This is only the
//! source proof. Moving writes also needs a destination and effects proof.
//!
//! O(rows + operands + locals). No recursive alias walks. Each scope
//! result and eligible local carries one previously established source.
//! Unknown uses invalidate their allocation, including uses after a copy.

mod append;
mod motion;
pub mod sink;
mod stream;
use super::operands;
use crate::ir::{
    Body, Callee, LocalStores, NONE, Providers, Root, Step, Tag, Topology, local_flags, local_words,
};
pub use append::{Append, Target};
pub use motion::forward;
pub use stream::{Piece, stream};

/// Semantics of an existing memory operation. Unknown calls never
/// establish a relation between their operands and their result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Memory {
    /// Allocate exactly the requested number of bytes.
    Fresh,
    /// Offset within the same allocation.
    Offset,
    /// Project the base pointer of an allocation.
    Base,
    /// Return its exact byte length.
    Length,
    /// Copy destination, source, byte count.
    Copy,
    /// Non-atomic scalar store or byte fill, destination first.
    Write,
    Other,
}

impl crate::replay::Put for Memory {
    fn put(&self, s: &mut crate::replay::Sink<'_>) {
        s.word(*self as u32);
    }
}

/// A candidate. No motion or deletion is justified by this result alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Transfer {
    pub allocation: usize,
    pub producer_base: usize,
    pub length: usize,
    pub consumer_base: usize,
    pub copy: usize,
}

#[derive(Default)]
struct Uses {
    bases: Vec<usize>,
    length: Option<usize>,
    copy: Option<(usize, usize)>,
    escaped: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Owner,
    Pointer(usize),
    Address(usize),
    Length,
}

type Origin = Option<(usize, Kind)>;

fn origin(table: &[Origin], word: u32) -> Origin {
    table.get(word as usize).copied().flatten()
}

fn private_sources(b: &Body) -> (Vec<u32>, Vec<u32>, LocalStores) {
    let stores = LocalStores::new(b);
    let mut source: Vec<_> = b
        .local_flags
        .iter()
        .enumerate()
        .map(|(l, flags)| {
            if flags & (local_flags::PARAM | local_flags::CAPTURED) != 0 {
                NONE
            } else {
                stores.unique(l).unwrap_or(NONE)
            }
        })
        .collect();
    // A projected read exposes a fresh owner to an additional user,
    // but does not invalidate the provenance of a pointer stored here.
    let mut pointers = source.clone();
    for i in 0..b.len() {
        if b.local_read(i).is_some() || (b.tags[i] == Tag::Store && b.view(b.data[i][0]).whole()) {
            continue;
        }
        local_words(b, i, &mut |l| {
            source[l as usize] = NONE;
            if b.tags[i] != Tag::Read {
                pointers[l as usize] = NONE;
            }
        });
    }
    (source, pointers, stores)
}

/// Returns transfers in allocation order. A second length observation,
/// even after the copy, defeats the proof. Only the first projected
/// pointer can feed the producer. Its derived writes remain to be checked
/// in the caller's closed producer region.
#[cfg(test)]
fn candidates(b: &Body, classify: &dyn Fn(&Callee) -> Memory) -> Vec<Transfer> {
    analyze(b, classify, &|_, _| false).map_or_else(Vec::new, |scan| scan.transfers)
}
struct Scan {
    memory: Vec<Memory>,
    topology: Topology,
    facts: Vec<Origin>,
    allocations: Vec<usize>,
    scopes: Vec<u32>,
    literals: Vec<bool>,
    snapshots: Vec<bool>,
    room: Vec<bool>,
    transfers: Vec<Transfer>,
}
// LLVM ValueTracking follows both select inputs and every incoming
// value of a phi. TIR already orders values before their users. Meet
// literal provenance once in that order, never walking a chain of joins.
// An unknown input, including a loop-carried value, loses the proof.
fn literal_source(
    b: &Body,
    i: usize,
    literals: &[bool],
    sources: &[u32],
    scopes: &[u32],
    topology: &Topology,
) -> bool {
    use crate::ir::{Ref, for_blocks, u32_of};
    use hd_types::Ty;
    if b.ty[i] != Ty::STRING {
        return false;
    }
    let known = |v: u32| match Ref(v).as_inst() {
        Some(x) => literals.get(x.0 as usize) == Some(&true),
        None => b.value_ty(v) == Some(Ty::STRING),
    };
    match b.tags[i] {
        Tag::Read => b
            .local_read(i)
            .map(|l| sources[l.idx()])
            .or_else(|| b.value_read(i))
            .is_some_and(known),
        Tag::Coerce if b.same_value_coercion(i) => known(b.data[i][0]),
        Tag::Scope if scopes[i] != NONE => known(scopes[i]),
        Tag::Scope | Tag::If | Tag::Match | Tag::SwitchInt | Tag::SwitchTag => {
            let mut seen = false;
            let mut all = true;
            for_blocks(b, i, |block| {
                if super::owner_takes_tail(b, u32_of(i), block) {
                    let k = block as usize;
                    seen = true;
                    all &= topology.label_of[k] == NONE && known(b.data[k][1]);
                }
            });
            seen && all
        }
        _ => false,
    }
}

// A copied string read pins immutable bytes (module.rt.string.bytes).
// A writable buffer owns its room exclusively (module.rt.buffer.not-copyable).
// Only combine these two proofs at a copy into such a room. The read stays
// before growth and its SSA use keeps the count live up to the moved copy.
fn projected_copy(b: &Body, i: usize) -> bool {
    b.tags[i] == Tag::Read
        && b.ty[i] == hd_types::Ty::STRING
        && b.data[i][1] == crate::ir::ReadMode::Copy as u32
        && !b.view(b.data[i][0]).whole()
}

fn analyze(
    b: &Body,
    classify: &dyn Fn(&Callee) -> Memory,
    room_pointer: &dyn Fn(&Body, u32) -> bool,
) -> Option<Scan> {
    let mut memory = vec![Memory::Other; b.len()];
    let mut allocations = Vec::new();
    for (i, tag) in b.tags.iter().enumerate() {
        if *tag == Tag::Call
            && matches!(b.call_providers(i), Providers::None)
            && let Some(callee) = b.callee(i)
        {
            memory[i] = classify(&callee);
            if memory[i] == Memory::Fresh && b.call_args(i).len() == 1 {
                allocations.push(i);
            }
        }
    }
    if allocations.is_empty() {
        return None;
    }
    let (sources, pointers, stores) = private_sources(b);
    let mut room = vec![false; b.len()];
    let mut snapshots = vec![false; b.len()];
    let mut places = hd_base::HashMap::default();
    let scopes = b.scope_forwarders(|| {});
    let topology = Topology::new(b);
    let owners = &topology.owner;
    let mut facts = vec![None; b.len()];
    let mut literals = vec![false; b.len()];
    let mut uses: Vec<_> = allocations.iter().map(|_| Uses::default()).collect();
    let mut fresh = 0;
    let mut ops = Vec::new();
    for i in 0..b.len() {
        let [a, w] = b.data[i];
        literals[i] = literal_source(b, i, &literals, &sources, &scopes, &topology);
        let is_room = |v: u32| room.get(v as usize) == Some(&true);
        room[i] = match b.tags[i] {
            Tag::Read => {
                let p = b.view(a);
                let mut steps = p.steps(b);
                let base = match p.root {
                    Root::Local(l) => pointers[l as usize],
                    Root::Value(v) => v,
                    _ => NONE,
                };
                (is_room(base)
                    && (p.whole()
                        || (steps.next() == Some(crate::ir::Proj::Field(0))
                            && steps.next().is_none())))
                    || (!p.whole() && *places.entry(a).or_insert_with(|| room_pointer(b, a)))
            }
            Tag::Scope => is_room(scopes[i]),
            Tag::Coerce if b.same_value_coercion(i) => is_room(a),
            Tag::Call if memory[i] == Memory::Offset => {
                b.call_args(i).first().is_some_and(|v| is_room(*v))
            }
            _ => false,
        };
        // Pattern bindings can be numbered after the arm reading them.
        // Look through exactly one unique store, without chasing a cycle.
        // A call result of string type owns its immutable bytes. Keep
        // the call in place. Only its data read can move, and only to
        // a disjoint room. A single-exit scope preserves that identity.
        snapshots[i] = (b.ty[i] == hd_types::Ty::STRING
            && (b.tags[i] == Tag::Call
                || (b.tags[i] == Tag::Scope && snapshots.get(scopes[i] as usize) == Some(&true))))
            || projected_copy(b, i)
            || (b.ty[i] == hd_types::Ty::STRING
                && b.tags[i] == Tag::Read
                && w == crate::ir::ReadMode::Copy as u32
                && b.local_read(i)
                    .and_then(|l| stores.unique(l.idx()))
                    .is_some_and(|v| (v as usize) < b.len() && projected_copy(b, v as usize)));
        let get = |v| origin(&facts, v);
        let mut allowed = NONE;
        let result = match b.tags[i] {
            Tag::Read => {
                if let Some(l) = b.local_read(i) {
                    get(sources[l.idx()])
                } else if let Some(v) = b.value_read(i) {
                    allowed = v;
                    get(v)
                } else if let Some((v, Step::Field(0))) = b.read_step(i)
                    && let Some((k, Kind::Pointer(base))) = get(v)
                {
                    allowed = v;
                    Some((k, Kind::Address(base)))
                } else {
                    None
                }
            }
            Tag::Store if matches!(b.view(a).root, Root::Local(l) if sources[l as usize] == w) => {
                allowed = w;
                None
            }
            Tag::Coerce if b.same_value_coercion(i) => {
                allowed = a;
                get(a)
            }
            Tag::Break
                if let Some(&target) = b.label_inst.get(a as usize)
                    && let Some(&scope) = owners.get(target as usize)
                    && scopes.get(scope as usize) == Some(&w) =>
            {
                allowed = w;
                None
            }
            Tag::Scope => get(scopes[i]),
            Tag::Call => match (memory[i], b.call_args(i)) {
                (Memory::Fresh, [_]) => {
                    let id = fresh;
                    fresh += 1;
                    Some((id, Kind::Owner))
                }
                (Memory::Base | Memory::Length, [v]) if let Some((k, Kind::Owner)) = get(*v) => {
                    allowed = *v;
                    if memory[i] == Memory::Base {
                        uses[k].bases.push(i);
                        Some((k, Kind::Pointer(i)))
                    } else {
                        let u = &mut uses[k];
                        u.escaped |= u.length.replace(i).is_some();
                        Some((k, Kind::Length))
                    }
                }
                (Memory::Copy, [dst, src, n]) => {
                    if let Some((k, Kind::Address(base))) = get(*src)
                        && get(*n) == Some((k, Kind::Length))
                        && get(*dst).is_none()
                    {
                        let u = &mut uses[k];
                        u.escaped |= u.copy.replace((base, i)).is_some();
                        allowed = *src;
                    }
                    None
                }
                _ => None,
            },
            _ => None,
        };
        operands(b, i, &mut ops);
        for op in &ops {
            if op.value != allowed
                && let Some((k, kind)) = get(op.value)
            {
                let u = &mut uses[k];
                match kind {
                    Kind::Length => {}
                    Kind::Address(base) if u.bases.first() == Some(&base) && u.length.is_none() => {
                    }
                    _ => u.escaped = true,
                }
            }
        }
        facts[i] = result;
    }
    let transfers = allocations
        .iter()
        .copied()
        .zip(uses)
        .filter_map(|(allocation, u)| {
            let [producer_base, consumer_base] = *u.bases.as_slice() else {
                return None;
            };
            let length = u.length?;
            let (base, copy) = u.copy?;
            (!u.escaped
                && producer_base < length
                && length < consumer_base
                && consumer_base == base)
                .then_some(Transfer {
                    allocation,
                    producer_base,
                    length,
                    consumer_base,
                    copy,
                })
        })
        .collect();
    Some(Scan {
        memory,
        topology,
        facts,
        allocations,
        scopes,
        literals,
        snapshots,
        room,
        transfers,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{BodyKind, Place, PlaceRoot, Proj, ReadMode, Ref, TirBuilder};
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_types::{Ty, TyList};
    const AT: NodeIdx = NodeIdx::NONE;

    fn classify(c: &Callee) -> Memory {
        let Callee::Item { def, .. } = c else {
            return Memory::Other;
        };
        match def.raw() {
            1 => Memory::Fresh,
            2 => Memory::Base,
            3 => Memory::Length,
            4 => Memory::Copy,
            6 => Memory::Write,
            _ => Memory::Other,
        }
    }

    fn call(b: &mut TirBuilder, id: u32, args: &[Ref], ty: Ty) -> Ref {
        b.call(
            &Callee::Item {
                def: DefId::from_raw(id),
                targs: TyList::EMPTY,
            },
            args,
            Providers::None,
            ty,
            AT,
        )
    }
    fn address(b: &mut TirBuilder, v: Ref) -> Ref {
        let p = call(b, 2, &[v], Ty::I32);
        let r = b.place(&Place {
            root: PlaceRoot::Value(p),
            proj: vec![Proj::Field(0)],
        });
        b.emit(Tag::Read, r, ReadMode::Use as u32, Ty::I32, AT)
    }
    #[derive(Clone, Copy, Debug)]
    enum Usage {
        Whole,
        Twice,
        Observe,
        Partial,
        Retain,
        Overwrite,
    }
    fn sample(usage: Usage, depth: usize) -> Body {
        let mut b = TirBuilder::new(DefId::from_raw(15), BodyKind::Fn);
        let block = b.open_block();
        let n = b.const_value(Ty::I32, 12);
        let dst = b.const_value(Ty::I32, 64);
        let mut v = call(&mut b, 1, &[n], Ty::STRING);
        for _ in 0..depth {
            let l = b.local(Ty::STRING, Symbol::NONE, 0, AT);
            b.set(l, v, AT);
            if matches!(usage, Usage::Overwrite) {
                b.set(l, v, AT);
            }
            v = b.get(l, ReadMode::Use, Ty::STRING, AT);
        }
        let _producer = address(&mut b, v);
        let length = call(&mut b, 3, &[v], Ty::I32);
        let src = address(&mut b, v);
        let count = if matches!(usage, Usage::Partial) {
            b.const_value(Ty::I32, 6)
        } else {
            length
        };
        call(&mut b, 4, &[dst, src, count], Ty::VOID);
        match usage {
            Usage::Twice => {
                call(&mut b, 4, &[dst, src, count], Ty::VOID);
            }
            Usage::Observe => {
                call(&mut b, 3, &[v], Ty::I32);
            }
            Usage::Retain => {
                call(&mut b, 5, &[v], Ty::VOID);
            }
            Usage::Whole | Usage::Partial | Usage::Overwrite => {}
        }
        let root = b.close_block(block, None, Ty::VOID, AT);
        b.finish(root, &[]).expect("well-formed transfer")
    }

    #[test]
    fn whole_transfer_through_private_locals() {
        for depth in [0, 1, 1024] {
            let b = sample(Usage::Whole, depth);
            let visited = std::cell::Cell::new(0);
            let result = candidates(&b, &|c| {
                visited.set(visited.get() + 1);
                classify(c)
            });
            assert_eq!(result.len(), 1);
            assert_eq!(visited.get(), 5);
        }
    }

    #[test]
    fn extra_uses_and_partial_transfers_keep_the_allocation() {
        for usage in [
            Usage::Twice,
            Usage::Observe,
            Usage::Partial,
            Usage::Retain,
            Usage::Overwrite,
        ] {
            assert!(
                candidates(&sample(usage, 1), &classify).is_empty(),
                "{usage:?}"
            );
        }
    }

    // Allocation, private fill, arbitrary reservation, full copy, publication.
    // A user-visible effect among the private writes prevents sinking them.
    fn transfers(count: usize, barrier: bool, leak: bool) -> Body {
        use hd_types::Prim;
        let mut b = TirBuilder::new(DefId::from_raw(15), BodyKind::Fn);
        let block = b.open_block();
        let size = Ty::prim(Prim::Usize);
        let n = b.const_value(size, 1);
        let byte = b.const_value(Ty::prim(Prim::U8), 65);
        for _ in 0..count {
            let owner = call(&mut b, 1, &[n], Ty::STRING);
            let ptr = address(&mut b, owner);
            if barrier {
                call(&mut b, 5, &[], Ty::VOID);
            }
            call(&mut b, 6, &[ptr, byte], Ty::VOID);
            if leak {
                call(&mut b, 5, &[ptr], Ty::VOID);
            }
            let length = call(&mut b, 3, &[owner], size);
            let dst = call(&mut b, 7, &[length], size);
            let src = address(&mut b, owner);
            call(&mut b, 4, &[dst, src, length], Ty::VOID);
            call(&mut b, 8, &[length], Ty::VOID);
        }
        let root = b.close_block(block, None, Ty::VOID, AT);
        b.finish(root, &[]).expect("well-formed transfer")
    }

    #[test]
    fn conditional_stores_stay_guarded_and_effects_prevent_motion() {
        for effect in [false, true] {
            let mut b = TirBuilder::new(DefId::from_raw(15), BodyKind::Fn);
            let block = b.open_block();
            let size = Ty::prim(hd_types::Prim::Usize);
            let n = b.const_value(size, 1);
            let byte = b.const_value(Ty::prim(hd_types::Prim::U8), 65);
            let test = call(&mut b, 5, &[], Ty::BOOL);
            let owner = call(&mut b, 1, &[n], Ty::STRING);
            let ptr = address(&mut b, owner);
            call(&mut b, 6, &[ptr, byte], Ty::VOID);
            let empty = b.open_block();
            b.close_block(empty, None, Ty::VOID, AT);
            let yes = b.open_block();
            if effect {
                call(&mut b, 5, &[], Ty::VOID);
            }
            call(&mut b, 6, &[ptr, byte], Ty::VOID);
            let yes = b.close_block(yes, None, Ty::VOID, AT);
            let arms = b.refs_record(&[yes, Ref(NONE)]);
            b.emit(Tag::If, test.0, arms, Ty::VOID, AT);
            let length = call(&mut b, 3, &[owner], size);
            let dst = call(&mut b, 7, &[length], size);
            let src = address(&mut b, owner);
            call(&mut b, 4, &[dst, src, length], Ty::VOID);
            let root = b.close_block(block, None, Ty::VOID, AT);
            let mut body = b.finish(root, &[]).unwrap();
            assert_eq!(
                forward(&mut body, &classify, &|_, _| false).unwrap(),
                !effect
            );
            assert!(crate::ir::verify(&body).is_empty());
            assert_eq!(body.tags.iter().filter(|&&t| t == Tag::If).count(), 1);
        }
    }

    #[test]
    fn snapshots_need_both_a_live_copy_and_a_disjoint_room() -> Result<(), String> {
        let size = Ty::prim(hd_types::Prim::Usize);
        for (mode, room, expected) in [
            (None, true, true),
            (None, false, false),
            (Some(ReadMode::Copy), true, true),
            (Some(ReadMode::Borrow), true, false),
            (Some(ReadMode::Copy), false, false),
        ] {
            let mut b = TirBuilder::new(DefId::from_raw(15), BodyKind::Fn);
            let block = b.open_block();
            let n = b.const_value(size, 1);
            let record = call(&mut b, 5, &[], Ty::I32);
            let field = |b: &mut TirBuilder, value| {
                b.place(&Place {
                    root: PlaceRoot::Value(value),
                    proj: vec![Proj::Field(0)],
                })
            };
            let text = field(&mut b, record);
            let input = if let Some(mode) = mode {
                b.emit(Tag::Read, text, mode as u32, Ty::STRING, AT)
            } else {
                call(&mut b, 5, &[], Ty::STRING)
            };
            let owner = call(&mut b, 1, &[n], Ty::STRING);
            let ptr = address(&mut b, owner);
            let source = address(&mut b, input);
            call(&mut b, 4, &[ptr, source, n], Ty::VOID);
            let length = call(&mut b, 3, &[owner], size);
            let buffer = call(&mut b, 7, &[length], Ty::I32);
            let place = field(&mut b, buffer);
            let dst = b.emit(Tag::Read, place, ReadMode::Copy as u32, size, AT);
            let src = address(&mut b, owner);
            call(&mut b, 4, &[dst, src, length], Ty::VOID);
            let root = b.close_block(block, None, Ty::VOID, AT);
            let mut body = b.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
            assert_eq!(
                forward(&mut body, &classify, &|_, p| room && p == place)?,
                expected
            );
            assert!(crate::ir::verify(&body).is_empty());
        }
        Ok(())
    }

    #[test]
    fn every_input_of_a_join_must_have_immutable_storage() -> Result<(), String> {
        use hd_types::Prim;
        for (depth, dynamic) in [(1, false), (1024, false), (1024, true)] {
            let mut b = TirBuilder::new(DefId::from_raw(15), BodyKind::Fn);
            let block = b.open_block();
            let size = Ty::prim(Prim::Usize);
            let n = b.const_value(size, 1);
            let condition = call(&mut b, 5, &[], Ty::BOOL);
            let mut input = if dynamic {
                call(&mut b, 5, &[], Ty::STRING)
            } else {
                b.const_str("a")
            };
            for _ in 0..depth {
                let yes = b.open_block();
                let yes = b.close_block(yes, Some(input), Ty::STRING, AT);
                let no = b.open_block();
                let other = b.const_str("b");
                let no = b.close_block(no, Some(other), Ty::STRING, AT);
                let arms = b.refs_record(&[yes, no]);
                let choice = b.emit(Tag::If, condition.0, arms, Ty::STRING, AT);
                let local = b.local(Ty::STRING, Symbol::NONE, 0, AT);
                b.set(local, choice, AT);
                input = b.get(local, ReadMode::Use, Ty::STRING, AT);
            }
            let owner = call(&mut b, 1, &[n], Ty::STRING);
            let ptr = address(&mut b, owner);
            let source = address(&mut b, input);
            call(&mut b, 4, &[ptr, source, n], Ty::VOID);
            let length = call(&mut b, 3, &[owner], size);
            let dst = call(&mut b, 7, &[length], size);
            let src = address(&mut b, owner);
            call(&mut b, 4, &[dst, src, length], Ty::VOID);
            let root = b.close_block(block, None, Ty::VOID, AT);
            let mut body = b.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
            // A fallback location with no numeric local uses zero.
            // It does not refer to the string stored in local zero.
            body.fallback.push([condition.0, 0]);
            assert_eq!(forward(&mut body, &classify, &|_, _| false)?, !dynamic);
            assert_eq!(body.fallback, [[condition.0, 0]]);
            assert!(crate::ir::verify(&body).is_empty());
        }
        Ok(())
    }

    #[test]
    fn writes_run_after_reservation_and_before_publication() {
        for count in [1, 1024] {
            let mut body = transfers(count, false, false);
            let calls = std::cell::Cell::new(0);
            assert!(
                forward(
                    &mut body,
                    &|c| {
                        calls.set(calls.get() + 1);
                        classify(c)
                    },
                    &|_, _| false
                )
                .unwrap()
            );
            assert_eq!(calls.get(), count * 8);
            assert!(crate::ir::verify(&body).is_empty());
            let ids: Vec<_> = (0..body.len())
                .filter_map(|i| {
                    if body.tags[i] != Tag::Call {
                        return None;
                    }
                    match body.callee(i)? {
                        Callee::Item { def, .. } => Some(def.raw()),
                        Callee::TraitMethod { .. } => None,
                    }
                })
                .collect();
            assert_eq!(ids, [7, 6, 8].repeat(count));
        }
    }

    #[test]
    fn effect_or_escaping_address_keeps_the_original_order() {
        for (barrier, leak) in [(true, false), (false, true)] {
            let mut body = transfers(1, barrier, leak);
            let before = body.data.clone();
            assert!(!forward(&mut body, &classify, &|_, _| false).unwrap());
            assert_eq!(body.data, before);
        }
    }
}
