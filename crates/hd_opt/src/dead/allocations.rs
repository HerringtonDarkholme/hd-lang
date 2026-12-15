//! LLVM `InstCombine`'s `isAllocSiteRemovable`, over the raw-memory effects
//! classified by the driver. A fresh address gets one origin. Walk its
//! SSA uses in instruction order and retain the entire group if any use
//! observes or escapes it. An effectful argument is still evaluated.
//! O(rows + operand words) time and O(rows) memory. No use-chain search.
use hd_tir::ir::{Body, Callee, NONE, Providers, Role, Root, Tag, Word, slots, u32_of};
use hd_tir::own::CallMemory;
use hd_types::Ty;

/// The caller supplies only operations with no further observable effect.
/// In particular, an arbitrary writer or atomic access is not a plain
/// write. A deallocation is a write to the block it consumes.
pub fn remove(
    b: &mut Body,
    memory: &dyn Fn(&Callee) -> CallMemory,
    drops: &dyn Fn(Ty) -> bool,
) -> bool {
    use CallMemory::{Allocate, Derive, Load, Write};
    let mut operations = Vec::new();
    for (i, &tag) in b.tags.iter().enumerate() {
        super::charge();
        if tag == Tag::Call
            && b.call_providers(i) == Providers::None
            && b.call_lends(i) == 0
            && let Some(callee) = b.callee(i)
        {
            let op = memory(&callee);
            if matches!(op, Allocate | Derive(_) | Load(_) | Write(_)) {
                operations.push((i, op));
            }
        }
    }
    if !operations.iter().any(|(_, op)| matches!(op, Allocate)) {
        return false;
    }
    let mut origin = vec![NONE; b.len()];
    let mut member = vec![NONE; b.len()];
    let mut live = vec![false; b.len()];
    let mut operations = operations.into_iter().peekable();
    for (i, &tag) in b.tags.iter().enumerate() {
        super::charge();
        let producer = |v: u32| origin.get(v as usize).copied().unwrap_or(NONE);
        let mut accepted = None;
        let mut result = NONE;
        if let Some((_, op)) = operations.next_if(|&(at, _)| at == i) {
            let args = b.call_args(i);
            super::charge_n(args.len());
            if !drops(b.ty[i])
                && args
                    .iter()
                    .all(|&arg| b.value_ty(arg).is_some_and(|ty| !drops(ty)))
            {
                match op {
                    Allocate => {
                        result = u32_of(i);
                        member[i] = result;
                    }
                    Derive(k) | Load(k) | Write(k) if let Some(&word) = args.get(k as usize) => {
                        let root = producer(word);
                        if root != NONE && (!matches!(op, Write(_)) || b.ty[i] == Ty::VOID) {
                            member[i] = root;
                            accepted = Some((word, Role::Arg(u32::from(k))));
                            if matches!(op, Derive(_)) {
                                result = root;
                            }
                        }
                    }
                    _ => {}
                }
            }
        } else if tag == Tag::Store
            && let Root::Ptr(word) = b.view(b.data[i][0]).root
            && b.value_ty(b.data[i][1]).is_some_and(|ty| !drops(ty))
        {
            member[i] = producer(word);
            accepted = Some((word, Role::Lend));
        } else if b.same_value_coercion(i) {
            result = producer(b.data[i][0]);
            member[i] = result;
        }
        slots(b, i, |_, v, kind| {
            super::charge();
            if !matches!(kind, Word::Value(_) | Word::Provider | Word::ProviderRef) {
                return;
            }
            if matches!(kind,Word::Value(role) if accepted==Some((v,role)))
                || (result != NONE && tag == Tag::Coerce)
            {
                return;
            }
            if let Some(&root) = member.get(v as usize)
                && root != NONE
            {
                live[root as usize] = true;
            }
        });
        origin[i] = result;
    }
    // A loan's metadata is an observation even where the operand schema
    // marks its reference as an instruction rather than a value.
    for (i, &tag) in b.tags.iter().enumerate() {
        if tag == Tag::LoanBegin
            && let Some(&root) = member.get(b.data[i][0] as usize)
            && root != NONE
        {
            live[root as usize] = true;
        }
    }
    let gone = |row: u32| {
        member
            .get(row as usize)
            .is_some_and(|&root| root != NONE && !live[root as usize])
    };
    if !(0..b.len()).any(|i| gone(u32_of(i))) {
        return false;
    }
    let empty = b.push_record(&[]);
    for i in 0..b.len() {
        if gone(u32_of(i)) {
            b.tags[i] = Tag::Block;
            b.data[i] = [empty, NONE];
            b.ty[i] = Ty::VOID;
        }
    }
    b.fallback.retain(|r| !gone(r[0]));
    b.loan_slots.retain(|r| !gone(r.call));
    b.held_args.retain(|&(x, y)| !gone(x) && !gone(y));
    true
}
