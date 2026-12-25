//! The one builder of a generic instance's body
//! (`docs/future-work/INSTANCE_TIR.md` at 421bcec83, "One builder"): its item's body
//! cloned once, every type it records substituted at the instance's type
//! arguments, and each trait call chosen through a bound chosen again at
//! its now concrete receiver, as an impl or builtin call. Swift's
//! `GenericSpecializer` does the same per substitution map: one clone of
//! the generic SIL function, its types mapped through the map, its
//! witness-method calls devirtualized.
//!
//! Cost: at most one clone of the body, one pass over its type columns and
//! records, and [`crate::subst`] once per distinct type and each distinct type
//! list's items once ([`substitute_body`]); one pass over the calls to
//! rechoose. So an instance costs its body's size plus its distinct
//! types, never the program's. A further body scan freezes enclosing
//! substitutions: one argument scan and one linear sorted merge per distinct
//! prior context, shared by matching local instantiations.

use std::borrow::Cow;
use std::cell::RefCell;

use hd_base::{DefId, HashMap};
use hd_tir::inline::{Chosen, rechoose};
use hd_tir::ir::{Body, u32_of};
use hd_tir::replay::{pass, recording};
use hd_types::{ConstValue, InternPool, Prim, Ty, TyData, TyList};

use crate::ProgramEnv;

/// Instance `(item, args)`'s body from `generic`, its item's body as
/// checked: types
/// substituted ([`crate::subst`]) and bound calls chosen by `pick`, which answers
/// as collection selects. A non-generic callee copy passes empty `args`;
/// a non-generic item's own instance body needs no copy. A borrowed template is
/// cloned once; an already fresh body is consumed without another clone.
#[must_use]
pub fn instantiate(
    pool: &InternPool,
    env: &dyn ProgramEnv,
    item: DefId,
    args: TyList,
    generic: Cow<'_, Body>,
    pick: &dyn Fn(DefId, Ty, TyList) -> Option<Chosen>,
) -> Body {
    // A body with generic local functions instantiates its own part: each
    // function is an instance of its own (`hd_tir::ir::lift`). A malformed
    // body is left as it is, and the owned verifier rejects it.
    let own_part = |generic: Cow<'_, Body>| match hd_tir::ir::item_template(&generic) {
        Ok(Some(own)) => own,
        _ => generic.into_owned(),
    };
    if !recording() {
        let mut body = own_part(generic);
        fill(pool, env, item, args, &mut body, pick, &|_, answer| {
            answer()
        });
        return body;
    }
    let mut body = generic.into_owned();
    pass(
        || env.names(),
        "instantiate",
        &mut body,
        |body, rec| {
            rec.given("item", item);
            rec.given("args", args);
            // What `substitute` asks of the item, whatever its types.
            let owner = rec.ask("generics_owner", item, || env.generics_owner(item));
            if let Some((parent, _)) = rec.ask("parent", owner, || env.parent(owner)) {
                rec.ask("impl_head", parent, || env.impl_head(parent));
                rec.ask("trait_arity", parent, || env.trait_arity(parent));
            }
            let pick = |method: DefId, ty: Ty, targs: TyList| {
                rec.ask("pick", (method, ty, targs), || pick(method, ty, targs))
            };
            *body = own_part(Cow::Borrowed(body));
            fill(pool, env, item, args, body, &pick, &|t, answer| {
                rec.ask("close", t, answer)
            });
        },
    );
    body
}

/// Puts `item`'s arguments in `body`, each type closed by `close` of the
/// substituted one and what closes it, and picks its trait calls again.
fn fill(
    pool: &InternPool,
    env: &dyn ProgramEnv,
    item: DefId,
    args: TyList,
    body: &mut Body,
    pick: &dyn Fn(DefId, Ty, TyList) -> Option<Chosen>,
    close: &dyn Fn(Ty, &dyn Fn() -> Ty) -> Ty,
) {
    substitute_body(pool, body, &mut |t| {
        let t = crate::substitute(pool, env, item, args, t);
        if pool.has_opaque(t) || pool.has_assoc(t) {
            close(t, &|| crate::close(pool, env, t))
        } else {
            t
        }
    });
    bind_local_arguments(pool, env, item, args, body);
    rechoose(body, pick);
}

/// Sorted sparse substitutions carried by a local function value. Slot
/// indices are ordinary const arguments, so the wire and type mapper see
/// every bound type while no unused identity slot becomes a live type.
pub(crate) fn argument_bindings(pool: &InternPool, context: TyList) -> Option<Vec<(usize, Ty)>> {
    let values = pool.list_items(context);
    if !values.len().is_multiple_of(2) {
        return None;
    }
    let mut out = Vec::with_capacity(values.len() / 2);
    for pair in values.as_chunks::<2>().0 {
        let TyData::Const(ConstValue::Int {
            prim: Prim::U32,
            bits,
        }) = pool.get(pair[0])
        else {
            return None;
        };
        let index = usize::try_from(u32::try_from(bits).ok()?).ok()?;
        if out.last().is_some_and(|&(previous, _)| previous >= index) {
            return None;
        }
        out.push((index, pair[1]));
    }
    Some(out)
}

/// Capture the current generic environment before an inline copy changes
/// its caller. One body scan; one sorted merge per distinct prior context.
/// Context lists are interned and shared by all matching instantiations.
fn bind_local_arguments(
    pool: &InternPool,
    env: &dyn ProgramEnv,
    item: DefId,
    args: TyList,
    body: &mut Body,
) {
    if args == TyList::EMPTY {
        return;
    }
    let owner = env.generics_owner(item);
    bind_local_arguments_with(pool, owner, env.parent(owner), args, body, |_, _| {});
}

fn bind_local_arguments_with(
    pool: &InternPool,
    owner: DefId,
    parent: Option<(DefId, usize)>,
    args: TyList,
    body: &mut Body,
    mut visit: impl FnMut(usize, usize),
) {
    let Some(first_instantiation) = (0..body.len()).find(|&i| {
        visit(1, 0);
        body.is_instantiation(i)
    }) else {
        return;
    };
    let skip = parent.map_or(0, |p| p.1);
    visit(0, pool.list_items(args).len());
    let current: Vec<_> = pool
        .list_items(args)
        .iter()
        .enumerate()
        .filter_map(|(index, &ty)| {
            let identity = match pool.get(ty) {
                TyData::Param(p) if p.owner == owner => skip + usize::from(p.index) == index,
                TyData::Param(p) if parent.is_some_and(|(owner, _)| owner == p.owner) => {
                    usize::from(p.index) == index
                }
                _ => false,
            };
            (!identity).then_some((index, ty))
        })
        .collect();
    if current.is_empty() {
        return;
    }
    let mut memo = HashMap::default();
    for i in first_instantiation..body.len() {
        if i != first_instantiation {
            visit(1, 0);
        }
        if !body.is_instantiation(i) {
            continue;
        }
        let record = body.record(body.data[i][1]);
        let [start, count, first, own, ..] = *record else {
            continue;
        };
        let old = TyList(record.get(4).copied().unwrap_or(TyList::EMPTY.0));
        let context = *memo.entry(old).or_insert_with(|| {
            let previous = argument_bindings(pool, old)?;
            visit(0, previous.len());
            let (mut a, mut b) = (0, 0);
            let mut merged = Vec::with_capacity(2 * (current.len() + previous.len()));
            while a < current.len() || b < previous.len() {
                let (index, ty) =
                    if b == previous.len() || a < current.len() && current[a].0 < previous[b].0 {
                        let entry = current[a];
                        a += 1;
                        entry
                    } else {
                        let entry = previous[b];
                        b += 1;
                        if a < current.len() && current[a].0 == entry.0 {
                            a += 1;
                        }
                        entry
                    };
                visit(0, 1);
                let index = pool.intern_ty(&TyData::Const(ConstValue::Int {
                    prim: Prim::U32,
                    bits: u64::from(u32_of(index)),
                }));
                merged.extend([index, ty]);
            }
            Some(pool.list(&merged))
        });
        // A malformed context remains for the instantiation reader to reject.
        if let Some(context) = context {
            let at = u32_of(body.extra.len());
            body.extra.extend([5, start, count, first, own, context.0]);
            body.data[i][1] = at;
        }
    }
}

/// Whether every type an instance body records is settled enough to
/// copy or specialize: no projection left open and no poison (an opaque
/// result `subst` could not open), constants included; and unless `open`,
/// no type parameter or opaque type either. One pass over its columns.
#[must_use]
pub fn settled(pool: &InternPool, body: &Body, open: bool) -> bool {
    let types = || body.ty.iter().chain(&body.local_ty);
    let closed = |t: Ty| open || !(pool.has_param(t) || pool.has_opaque(t));
    types()
        .chain(body.consts.iter().map(|c| &c.0))
        .all(|&t| t != Ty::POISON)
        && types().all(|&t| !pool.has_assoc(t) && closed(t))
}

/// Maps every type `body` records through `ty` (`hd_tir::ir::map_body_types`),
/// calling `ty` once per distinct type, and rebuilding each distinct type
/// list once.
pub fn substitute_body(pool: &InternPool, body: &mut Body, ty: &mut dyn FnMut(Ty) -> Ty) {
    let ty = RefCell::new(ty);
    let types: RefCell<HashMap<Ty, Ty>> = RefCell::default();
    let lists: RefCell<HashMap<TyList, TyList>> = RefCell::default();
    let one = |t: Ty| {
        if let Some(&u) = types.borrow().get(&t) {
            return u;
        }
        let u = (ty.borrow_mut())(t);
        types.borrow_mut().insert(t, u);
        u
    };
    let list = |l: TyList| {
        if let Some(&m) = lists.borrow().get(&l) {
            return m;
        }
        let items: Vec<Ty> = pool.list_items(l).iter().map(|&t| one(t)).collect();
        let m = pool.list(&items);
        lists.borrow_mut().insert(l, m);
        m
    };
    hd_tir::ir::map_body_types(body, &one, &list);
}

/// Closes a body that names no type parameter, about to become an
/// instance body (a non-generic item's own body, a generated one, or a
/// body the inliner copied callee code into): every opaque result it
/// records opened and every projection normalized, as [`crate::subst`] closes
/// a generic instance's types, so no pass after it substitutes
/// (`docs/future-work/INSTANCE_TIR.md` at 421bcec83, "Passes and emission"). Returns
/// whether anything was open.
///
/// Cost: one pass over the type columns and record type words, each an
/// O(1) flag test; only a body with an open type is mapped
/// ([`substitute_body`]: one [`crate::subst`] per distinct type).
pub fn close_body(pool: &InternPool, env: &dyn ProgramEnv, body: &mut Body) -> bool {
    pass(
        || env.names(),
        "close_body",
        body,
        |body, rec| {
            close_types(pool, body, &|t| {
                rec.ask("close", t, || crate::close(pool, env, t))
            })
        },
    )
}

fn close_types(pool: &InternPool, body: &mut Body, close: &dyn Fn(Ty) -> Ty) -> bool {
    let open = |t: Ty| pool.has_opaque(t) || pool.has_assoc(t);
    let mut any = body.ty.iter().chain(&body.local_ty).any(|&t| open(t))
        || body.consts.iter().any(|&(t, _)| open(t));
    if !any {
        let extra = &body.extra;
        hd_tir::ir::record_type_words(body, &mut |at, word| {
            any = any
                || match word {
                    hd_tir::ir::TypeWord::Ty => open(Ty(extra[at])),
                    hd_tir::ir::TypeWord::List => {
                        pool.list_items(TyList(extra[at])).iter().any(|&t| open(t))
                    }
                };
        });
    }
    if any {
        substitute_body(pool, body, &mut |t| close(t));
    }
    any
}

#[cfg(test)]
mod tests {
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_tir::ir::{Body, BodyKind, Callee, Providers, Tag, TirBuilder, local_flags};
    use hd_types::{InternPool, ParamRef, Ty, TyData};

    use super::substitute_body;

    const F: DefId = DefId::from_raw(1);

    fn context(pool: &InternPool, pairs: &[(u32, Ty)]) -> hd_types::TyList {
        let mut values = Vec::new();
        for &(index, value) in pairs {
            values.push(pool.intern_ty(&TyData::Const(hd_types::ConstValue::Int {
                prim: hd_types::Prim::U32,
                bits: u64::from(index),
            })));
            values.push(value);
        }
        pool.list(&values)
    }

    fn instantiations(pool: &InternPool, width: usize, previous: hd_types::TyList) -> Body {
        let mut body = Body::new(F, BodyKind::Fn);
        let own = pool.list(&[Ty::BOOL]);
        for _ in 0..width {
            let at = hd_tir::ir::u32_of(body.extra.len());
            if previous == hd_types::TyList::EMPTY {
                body.extra.extend([4, 0, 0, 20, own.0]);
            } else {
                body.extra.extend([5, 0, 0, 20, own.0, previous.0]);
            }
            body.tags.push(Tag::Closure);
            body.data.push([1, at]);
            body.ty.push(Ty::VOID);
            body.syn.push(NodeIdx::NONE);
        }
        body
    }

    #[test]
    fn enclosing_bindings_are_shared_and_linear_in_width_and_depth() {
        let pool = InternPool::new();
        for depth in [1, 20] {
            for width in [100, 1000] {
                let args = pool.list(&vec![Ty::STRING; depth]);
                let mut body = instantiations(&pool, width, hd_types::TyList::EMPTY);
                let (mut rows, mut bindings) = (0, 0);
                super::bind_local_arguments_with(&pool, F, None, args, &mut body, |r, b| {
                    rows += r;
                    bindings += b;
                });
                assert_eq!(rows, width);
                assert_eq!(
                    bindings,
                    2 * depth,
                    "one input scan and one shared encoded context"
                );
                let first = body.record(body.data[0][1])[4];
                for i in 0..width {
                    assert_eq!(body.record(body.data[i][1])[4], first);
                }
                let got = super::argument_bindings(&pool, hd_types::TyList(first)).unwrap();
                assert_eq!(got, (0..depth).map(|i| (i, Ty::STRING)).collect::<Vec<_>>());
            }
        }
    }

    #[test]
    fn identity_slots_are_omitted_but_aliases_and_frozen_bindings_survive() {
        let pool = InternPool::new();
        let parent = DefId::from_raw(2);
        let inherited = pool.intern_ty(&TyData::Param(ParamRef {
            owner: parent,
            index: 0,
        }));
        let own = pool.intern_ty(&TyData::Param(ParamRef { owner: F, index: 0 }));
        let mut body = instantiations(&pool, 2, hd_types::TyList::EMPTY);
        super::bind_local_arguments_with(
            &pool,
            F,
            Some((parent, 1)),
            pool.list(&[inherited, own, own]),
            &mut body,
            |_, _| {},
        );
        let at = hd_types::TyList(body.record(body.data[0][1])[4]);
        assert_eq!(super::argument_bindings(&pool, at), Some(vec![(2, own)]));
        let previous = context(&pool, &[(0, Ty::STRING)]);
        let mut body = instantiations(&pool, 2, previous);
        super::bind_local_arguments_with(
            &pool,
            F,
            None,
            pool.list(&[Ty::I32, Ty::BOOL]),
            &mut body,
            |_, _| {},
        );
        let at = hd_types::TyList(body.record(body.data[0][1])[4]);
        assert_eq!(
            super::argument_bindings(&pool, at),
            Some(vec![(0, Ty::STRING), (1, Ty::BOOL)])
        );
        super::substitute_body(&pool, &mut body, &mut |ty| {
            if ty == Ty::STRING { Ty::I32 } else { ty }
        });
        let at = hd_types::TyList(body.record(body.data[0][1])[4]);
        assert_eq!(
            super::argument_bindings(&pool, at),
            Some(vec![(0, Ty::I32), (1, Ty::BOOL)])
        );
    }

    #[test]
    fn malformed_enclosing_binding_lists_are_rejected() {
        let pool = InternPool::new();
        assert_eq!(super::argument_bindings(&pool, pool.list(&[Ty::I32])), None);
        assert_eq!(
            super::argument_bindings(&pool, pool.list(&[Ty::I32, Ty::BOOL])),
            None
        );
        for pairs in [
            vec![(1, Ty::I32), (1, Ty::BOOL)],
            vec![(2, Ty::I32), (0, Ty::BOOL)],
        ] {
            assert_eq!(
                super::argument_bindings(&pool, context(&pool, &pairs)),
                None
            );
        }
    }

    /// `fn f(x: T)` calling `g::[T](x)` `n` times: `n` instructions and
    /// `n` callee records of the one type `T`.
    fn calls(pool: &InternPool, t: Ty, n: usize) -> Body {
        let at = NodeIdx::from_raw(0);
        let mut b = TirBuilder::new(F, BodyKind::Fn);
        let blk = b.open_block();
        let x = b.local(t, Symbol::from_raw(0), local_flags::PARAM, at);
        let callee = Callee::Item {
            def: DefId::from_raw(2),
            targs: pool.list(&[t]),
        };
        for _ in 0..n {
            let get = b.get(x, hd_tir::ir::ReadMode::Copy, t, at);
            b.call(&callee, &[get], Providers::None, t, at);
        }
        let root = b.close_block(blk, None, Ty::VOID, at);
        b.finish(root, &[]).expect("verifies")
    }

    /// Substitution asks for each distinct type once, at n and 10n
    /// instructions of one type: the body's columns and records are
    /// mapped, and the work per instance does not grow with repeats.
    #[test]
    fn each_distinct_type_is_substituted_once() {
        let pool = InternPool::new();
        let t = pool.intern_ty(&TyData::Param(ParamRef { owner: F, index: 0 }));
        for n in [10, 100] {
            let mut body = calls(&pool, t, n);
            let mut asked = Vec::new();
            substitute_body(&pool, &mut body, &mut |u| {
                asked.push(u);
                if u == t { Ty::I32 } else { u }
            });
            let distinct: hd_base::HashSet<Ty> = asked.iter().copied().collect();
            // `T` and the blocks' `void`, each once, however many calls.
            assert_eq!(asked.len(), distinct.len(), "n = {n}: {asked:?}");
            assert!(asked.len() <= 3, "n = {n}: {asked:?}");
            assert!(!body.ty.contains(&t) && !body.local_ty.contains(&t));
            let calls = (0..body.len())
                .filter(|&i| body.tags[i] == Tag::Call)
                .count();
            assert_eq!(calls, n);
            for i in (0..body.len()).filter(|&i| body.tags[i] == Tag::Call) {
                let Some(Callee::Item { targs, .. }) = body.callee(i) else {
                    panic!("call {i}");
                };
                assert_eq!(pool.list_items(targs), [Ty::I32]);
            }
        }
    }
}
