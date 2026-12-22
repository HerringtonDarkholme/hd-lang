//! The collection requests of one instance, in instruction order.
//! Like rustc's `items_of_instance`, the scan has no worklist. A request
//! names its operands by row in the immutable body. Only the drain assigns
//! instance keys, resolves choices and numbers crossings and vtables.

use hd_base::{DefId, HashSet};
use hd_tir::ir::{Body, Coercion, Tag, guard::Guards, u32_of};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Type,
    Dead,
    Call,
    CallValue,
    Primitive,
    Default,
    Closure,
    Adapter,
    VTable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Effect {
    pub at: u32,
    /// Request layout, table slots, data and drop glue before the action.
    /// Distinct source types can coincide after substitution, so the drain
    /// still deduplicates the concrete layouts it hashes.
    pub first: bool,
    pub action: Action,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Effects {
    pub rows: Vec<Effect>,
    /// Even a guard outside a selected closure used to schedule a revisit.
    pub guarded: bool,
}

/// Cost: one guard analysis and one linear scan. Keep the first use of
/// each type and each operation that can request code. A repeated type
/// cannot introduce data or drop glue its first use did not already reach.
pub(super) fn scan(
    body: &Body,
    scope: Option<(u32, &[u32])>,
    threads: bool,
    is_guard: impl Fn(DefId) -> bool,
) -> Effects {
    let dead = Guards::new(body, is_guard).dead(body, threads);
    let mut seen = HashSet::default();
    let mut rows = Vec::new();
    for (i, &tag) in body.tags.iter().enumerate() {
        if scope.is_some_and(|(own, subs)| subs[i] != own) {
            continue;
        }
        let at = u32_of(i);
        if dead.get(i) == Some(&true) {
            rows.push(Effect {
                at,
                first: false,
                action: Action::Dead,
            });
            continue;
        }
        let first = seen.insert(body.ty[i]);
        let action = match tag {
            Tag::Call | Tag::Await => Action::Call,
            Tag::CallValue => Action::CallValue,
            Tag::Prim => Action::Primitive,
            Tag::DefaultCall => Action::Default,
            Tag::Closure => Action::Closure,
            Tag::ItemRef => Action::Adapter,
            Tag::Coerce
                if body.record(body.data[i][1]).first()
                    == Some(&(Coercion::RefToTraitValue as u32)) =>
            {
                Action::VTable
            }
            _ if first => Action::Type,
            _ => continue,
        };
        rows.push(Effect { at, first, action });
    }
    Effects {
        rows,
        guarded: !threads && dead.contains(&true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hd_base::NodeIdx;
    use hd_tir::ir::{BodyKind, Callee, Providers, TirBuilder};
    use hd_types::{Ty, TyList};

    #[test]
    fn effects_keep_first_types_and_every_call_in_sub_body_order() {
        for width in [8, 128] {
            let item = DefId::from_raw(1);
            let mut b = TirBuilder::new(item, BodyKind::Fn);
            let mut subs = Vec::new();
            for i in 0..width {
                let block = b.open_block();
                b.close_block(block, None, Ty::VOID, NodeIdx::NONE);
                b.call(
                    &Callee::Item {
                        def: item,
                        targs: TyList::EMPTY,
                    },
                    &[],
                    Providers::None,
                    Ty::VOID,
                    NodeIdx::NONE,
                );
                subs.extend([i % 2; 2]);
            }
            let effects = scan(b.body(), Some((1, &subs)), false, |_| false);
            assert!(!effects.guarded);
            assert_eq!(effects.rows.len(), width as usize / 2 + 1);
            assert_eq!(
                effects.rows[0],
                Effect {
                    at: 2,
                    first: true,
                    action: Action::Type
                }
            );
            for (k, row) in effects.rows[1..].iter().enumerate() {
                assert_eq!(
                    *row,
                    Effect {
                        at: u32_of(4 * k + 3),
                        first: false,
                        action: Action::Call
                    }
                );
            }
        }
    }
}
