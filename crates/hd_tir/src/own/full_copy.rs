//! Find full copies from a fresh allocation before ownership elaboration.
//! Like LLVM `MemCpyOpt`'s `performCallSlotOptzn`, require the original base
//! and the full extent. Here both are dynamic values, often transported
//! through inlined scope results and parameter locals. This is only the
//! source proof. Moving writes also needs a destination and effects proof.
//!
//! O(rows + operands + locals). No recursive alias walks. Each scope
//! result and eligible local carries one previously established source.
//! Unknown uses invalidate their allocation, including uses after a copy.

use super::operands;
use crate::ir::{
    Body, Callee, LocalStores, NONE, Providers, Root, Step, Tag, Topology, local_flags, local_words,
};

/// Semantics of an existing memory operation. Unknown calls never
/// establish a relation between their operands and their result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Memory {
    /// Allocate exactly the requested number of bytes.
    Fresh,
    /// Project the base pointer of an allocation.
    Base,
    /// Return its exact byte length.
    Length,
    /// Copy destination, source, byte count.
    Copy,
    Other,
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

fn private_sources(b: &Body) -> Vec<u32> {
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
    for &[_, l] in &b.fallback {
        source[l as usize] = NONE;
    }
    for i in 0..b.len() {
        if b.local_read(i).is_some() || (b.tags[i] == Tag::Store && b.view(b.data[i][0]).whole()) {
            continue;
        }
        local_words(b, i, &mut |l| source[l as usize] = NONE);
    }
    source
}

/// Returns transfers in allocation order. A second length observation,
/// even after the copy, defeats the proof. Only the first projected
/// pointer can feed the producer. Its derived writes remain to be checked
/// in the caller's closed producer region.
#[must_use]
pub fn candidates(b: &Body, classify: &dyn Fn(&Callee) -> Memory) -> Vec<Transfer> {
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
        return Vec::new();
    }
    let sources = private_sources(b);
    let scopes = b.scope_forwarders(|| {});
    let owners = Topology::new(b).owner;
    let mut facts = vec![None; b.len()];
    let mut uses: Vec<_> = allocations.iter().map(|_| Uses::default()).collect();
    let mut fresh = 0;
    let mut ops = Vec::new();
    for i in 0..b.len() {
        let [a, w] = b.data[i];
        let get = |v| origin(&facts, v);
        let mut allowed = NONE;
        let mut result = None;
        match b.tags[i] {
            Tag::Read => {
                if let Some(l) = b.local_read(i) {
                    result = get(sources[l.idx()]);
                } else if let Some(v) = b.value_read(i) {
                    allowed = v;
                    result = get(v);
                } else if let Some((v, Step::Field(0))) = b.read_step(i)
                    && let Some((k, Kind::Pointer(base))) = get(v)
                {
                    allowed = v;
                    result = Some((k, Kind::Address(base)));
                }
            }
            Tag::Store if matches!(b.view(a).root,Root::Local(l) if sources[l as usize]==w) => {
                allowed = w;
            }
            Tag::Coerce if b.same_value_coercion(i) => {
                allowed = a;
                result = get(a);
            }
            Tag::Break
                if let Some(&target) = b.label_inst.get(a as usize)
                    && let Some(&scope) = owners.get(target as usize)
                    && scopes.get(scope as usize) == Some(&w) =>
            {
                allowed = w;
            }
            Tag::Scope => result = get(scopes[i]),
            Tag::Call => match (memory[i], b.call_args(i)) {
                (Memory::Fresh, [_]) => {
                    result = Some((fresh, Kind::Owner));
                    fresh += 1;
                }
                (Memory::Base | Memory::Length, [v]) => {
                    if let Some((k, Kind::Owner)) = get(*v) {
                        allowed = *v;
                        if memory[i] == Memory::Base {
                            uses[k].bases.push(i);
                            result = Some((k, Kind::Pointer(i)));
                        } else {
                            let u = &mut uses[k];
                            u.escaped |= u.length.replace(i).is_some();
                            result = Some((k, Kind::Length));
                        }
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
                }
                _ => {}
            },
            _ => {}
        }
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
    allocations
        .into_iter()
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
        .collect()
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
            _ => {}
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
}
