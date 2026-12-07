//! The verifier's missing-release check reads which parts of a value
//! every path took (#2513): a part taken on one path only still holds its
//! count on the other, as rustc's `MaybeInitializedPlaces` keeps it. The
//! body is the shape known-null left before 18911142c8: a field moved on
//! one branch only, the other field moved after, and no drop of the rest.
//! A path's state stays in one form across a join when a whole part and
//! its fields are taken on different paths, and a local's hold follows
//! the drop flag an `If` tests (#2861).

use super::{Balance, Topology, leaves_loop};
use crate::ir::{
    Body, BodyKind, Callee, Place, PlaceRoot, Proj, Providers, ReadMode, Ref, Tag, TirBuilder,
    local_flags,
};
use crate::own::tests::Cx;
use hd_base::{DefId, LocalId, NodeIdx, Symbol};
use hd_types::{Ty, TyList};

/// A struct of two `string` fields.
const PAIR: Ty = Ty(1_000_100);
/// A struct of a `PAIR` and a `string`.
const NEST: Ty = Ty(1_000_101);

/// [`Cx`], with `PAIR` and `NEST` counted and their fields as their
/// parts.
struct Pairs;

crate::own::test_cx::own_cx!(
    Pairs,
    [
        temporary_owner_name,
        pass,
        pass_value,
        received,
        holds_coll,
        may_write
    ],
    {
        fn counted(&self, ty: Ty) -> bool {
            ty == PAIR || ty == NEST || crate::own::OwnCx::counted(&Cx, ty)
        }
        fn parts(&self, ty: Ty, _: Option<u32>, out: &mut Vec<Ty>) -> bool {
            out.clear();
            out.extend([if ty == NEST { PAIR } else { Ty::STRING }, Ty::STRING]);
            ty == PAIR || ty == NEST
        }
        fn pool(&self) -> Option<&hd_types::InternPool> {
            None
        }
    }
);

const N: NodeIdx = NodeIdx::from_raw(1);

fn call(b: &mut TirBuilder, def: u32, args: &[Ref], ty: Ty) -> Ref {
    let callee = Callee::Item {
        def: DefId::from_raw(def),
        targs: TyList::EMPTY,
    };
    b.call(&callee, args, Providers::None, ty, N)
}

/// A read of `e.k` into callee 9, which takes it as a value: a `move`
/// once the body is built, as the passes decide it.
fn take(b: &mut TirBuilder, e: LocalId, k: u32, moves: &mut Vec<Ref>) {
    let at = b.place(&Place {
        root: PlaceRoot::Local(e),
        proj: vec![Proj::Field(k)],
    });
    let part = b.emit(Tag::Read, at, ReadMode::Use as u32, Ty::STRING, N);
    moves.push(part);
    call(b, 9, &[part], Ty::VOID);
}

/// `e := make(); if c: [take(e.0)] else: [take(e.0)]; take(e.1)`, each
/// arm taking `e.0` as its flag says, with no drop of `e` at the exit.
fn body((then_takes, else_takes): (bool, bool)) -> Result<Body, String> {
    let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
    let mut moves = Vec::new();
    let root = b.open_block();
    let c = b.local(Ty::BOOL, Symbol::from_raw(0), local_flags::PARAM, N);
    let e = b.local(PAIR, Symbol::from_raw(1), local_flags::ASSIGNED, N);
    let made = call(&mut b, 10, &[], PAIR);
    b.set(e, made, N);
    let cond = b.get(c, Ty::BOOL, N);
    let mut arm = |b: &mut TirBuilder, takes: bool| {
        let blk = b.open_block();
        if takes {
            take(b, e, 0, &mut moves);
        }
        b.close_block(blk, None, Ty::VOID, N)
    };
    let then = arm(&mut b, then_takes);
    let other = arm(&mut b, else_takes);
    let arms = b.refs_record(&[then, other]);
    b.emit(Tag::If, cond.0, arms, Ty::VOID, N);
    take(&mut b, e, 1, &mut moves);
    let root = b.close_block(root, None, Ty::VOID, N);
    let mut body = b.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
    for read in moves {
        body.data[read.0 as usize][1] = ReadMode::Move as u32;
    }
    Ok(body)
}

fn balance(body: &Body) -> Vec<String> {
    let topo = Topology::new(body);
    let neutral = vec![false; body.len()];
    let mut errors = Vec::new();
    Balance::new(body, &topo, &Pairs, &neutral).walk(&mut errors);
    errors.iter().map(|e| format!("{e:?}")).collect()
}

fn leaks(arms: (bool, bool)) -> Result<bool, String> {
    let errors = balance(&body(arms)?);
    Ok(!errors.is_empty()
        && errors
            .iter()
            .all(|e| e.contains("may hold a value at the exit")))
}

#[test]
fn a_part_taken_on_one_path_only_still_holds_its_count_at_the_exit() -> Result<(), String> {
    assert!(leaks((true, false))?);
    assert!(leaks((false, true))?);
    Ok(())
}

#[test]
fn a_part_no_path_took_holds_its_count_and_one_every_path_took_does_not() -> Result<(), String> {
    assert!(leaks((false, false))?);
    assert_eq!(balance(&body((true, true))?), Vec::<String>::new());
    Ok(())
}

/// The body `b` builds, in the elaborated form, which states its drops
/// and flags (`own::elaborate`): the checker's invariant 22 is not its.
fn elaborated(b: TirBuilder, root: Ref) -> Result<Body, String> {
    let mut body = b
        .finish_tolerating(root, &[], &[22])
        .map_err(|e| format!("{e:?}"))?;
    body.phase = crate::ir::Phase::Elaborated;
    Ok(body)
}

/// `Drop [e .k ...]`, the place of `e` at fields `path`.
fn drop_at(b: &mut TirBuilder, e: LocalId, path: &[u32]) -> Ref {
    let at = b.place(&Place {
        root: PlaceRoot::Local(e),
        proj: path.iter().map(|&k| Proj::Field(k)).collect(),
    });
    b.emit(Tag::Drop, at, 0, Ty::VOID, N)
}

/// `e: NEST := make(); if c: [drop e.0] else: [drop e.0.0; drop e.0.1
/// when `both`]; drop e.1`, with no drop of `e` at the exit.
fn nested(both: bool) -> Result<Body, String> {
    let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
    let root = b.open_block();
    let c = b.local(Ty::BOOL, Symbol::from_raw(0), local_flags::PARAM, N);
    let e = b.local(NEST, Symbol::from_raw(1), local_flags::ASSIGNED, N);
    let made = call(&mut b, 10, &[], NEST);
    b.set(e, made, N);
    let cond = b.get(c, Ty::BOOL, N);
    let blk = b.open_block();
    let _ = drop_at(&mut b, e, &[0]);
    let then = b.close_block(blk, None, Ty::VOID, N);
    let blk = b.open_block();
    let _ = drop_at(&mut b, e, &[0, 0]);
    if both {
        let _ = drop_at(&mut b, e, &[0, 1]);
    }
    let other = b.close_block(blk, None, Ty::VOID, N);
    let arms = b.refs_record(&[then, other]);
    b.emit(Tag::If, cond.0, arms, Ty::VOID, N);
    let _ = drop_at(&mut b, e, &[1]);
    let root = b.close_block(root, None, Ty::VOID, N);
    elaborated(b, root)
}

/// One path drops `e.0` whole and the other each field of it: after the
/// join `e.0` is empty, and with `e.1` dropped so is `e`. One field left
/// on a path still holds its count there.
#[test]
fn a_part_taken_whole_on_one_path_and_by_fields_on_another_is_empty() -> Result<(), String> {
    assert_eq!(balance(&nested(true)?), Vec::<String>::new());
    let errors = balance(&nested(false)?);
    assert!(
        errors.len() == 1 && errors[0].contains("may hold a value at the exit"),
        "{errors:?}"
    );
    Ok(())
}

/// `e: PAIR := make()`, its drop flag `f` set at `path`, then
/// `if <f, or c when not `flag`>: [drop e at path]`; `drop e.1` after
/// when `path` is `e.0`. No drop of `e` at the exit.
fn flagged(path: &[u32], flag: bool) -> Result<Body, String> {
    let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
    let root = b.open_block();
    let c = b.local(Ty::BOOL, Symbol::from_raw(0), local_flags::PARAM, N);
    let e = b.local(PAIR, Symbol::from_raw(1), local_flags::ASSIGNED, N);
    let f = b.local(Ty::BOOL, Symbol::from_raw(2), local_flags::ASSIGNED, N);
    let made = call(&mut b, 10, &[], PAIR);
    b.set(e, made, N);
    let at = b.place(&Place {
        root: PlaceRoot::Local(e),
        proj: path.iter().map(|&k| Proj::Field(k)).collect(),
    });
    b.emit(Tag::FlagSet, at, f.raw(), Ty::VOID, N);
    let cond = b.get(if flag { f } else { c }, Ty::BOOL, N);
    let blk = b.open_block();
    let _ = drop_at(&mut b, e, path);
    let then = b.close_block(blk, None, Ty::VOID, N);
    let arms = b.refs_record(&[then, Ref(crate::ir::NONE)]);
    b.emit(Tag::If, cond.0, arms, Ty::VOID, N);
    if !path.is_empty() {
        let _ = drop_at(&mut b, e, &[1]);
    }
    let root = b.close_block(root, None, Ty::VOID, N);
    elaborated(b, root)
}

/// A local, or a part of it, holds nothing on the arm where its drop
/// flag is clear, as `own::elaborate`'s drops read it: the drop under the
/// flag empties it on every path. The same drop under a condition that
/// is no flag leaves it holding a value on the other arm.
#[test]
fn a_drop_under_its_flag_leaves_its_place_empty_on_both_arms() -> Result<(), String> {
    for path in [&[][..], &[0]] {
        assert_eq!(
            balance(&flagged(path, true)?),
            Vec::<String>::new(),
            "{path:?}"
        );
        let errors = balance(&flagged(path, false)?);
        assert!(
            errors.len() == 1 && errors[0].contains("may hold a value at the exit"),
            "{path:?}: {errors:?}"
        );
    }
    Ok(())
}

/// `v := make()`, its drop flag `f` set, then `if <f, or c when not
/// `flag`>: [drop v]`: a value's hold follows its flag as a local's does.
fn flagged_value(flag: bool) -> Result<Body, String> {
    let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
    let root = b.open_block();
    let c = b.local(Ty::BOOL, Symbol::from_raw(0), local_flags::PARAM, N);
    let f = b.local(Ty::BOOL, Symbol::from_raw(2), local_flags::ASSIGNED, N);
    let made = call(&mut b, 10, &[], PAIR);
    let at = b.place(&Place {
        root: PlaceRoot::Value(made),
        proj: vec![],
    });
    b.emit(Tag::FlagSet, at, f.raw(), Ty::VOID, N);
    let cond = b.get(if flag { f } else { c }, Ty::BOOL, N);
    let blk = b.open_block();
    b.emit(Tag::Drop, at, 0, Ty::VOID, N);
    let then = b.close_block(blk, None, Ty::VOID, N);
    let arms = b.refs_record(&[then, Ref(crate::ir::NONE)]);
    b.emit(Tag::If, cond.0, arms, Ty::VOID, N);
    let root = b.close_block(root, None, Ty::VOID, N);
    elaborated(b, root)
}

#[test]
fn a_value_dropped_under_its_flag_is_not_owned_on_either_arm() -> Result<(), String> {
    assert_eq!(balance(&flagged_value(true)?), Vec::<String>::new());
    let errors = balance(&flagged_value(false)?);
    assert!(
        errors.len() == 1 && errors[0].contains("is still owned where its sub-body ends"),
        "{errors:?}"
    );
    Ok(())
}

/// `loop: if c: [drop x; <end>]`, `<end>` a `Return`, a `Break` of the
/// loop or a `Continue` of it, then `Continue` at the loop's end: the
/// drop leaves the loop unless `<end>` goes round again, or a statement
/// between the drop and `<end>` runs a block.
#[test]
fn a_write_leaves_its_loop_when_its_block_ends_in_a_way_out() -> Result<(), String> {
    for (end, nested, leaves) in [
        (Tag::Return, false, true),
        (Tag::Break, false, true),
        (Tag::Continue, false, false),
        (Tag::Return, true, false),
    ] {
        let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
        let zero = b.const_value(Ty::I32, 0);
        let root = b.open_block();
        let c = b.local(Ty::BOOL, Symbol::from_raw(0), local_flags::PARAM, N);
        let x = b.local(PAIR, Symbol::from_raw(1), local_flags::PARAM, N);
        let lp = b.open_loop();
        let body = b.open_block();
        let cond = b.get(c, Ty::BOOL, N);
        let arm = b.open_block();
        let dropped = drop_at(&mut b, x, &[]);
        if nested {
            let inner = b.open_block();
            let then = b.close_block(inner, None, Ty::VOID, N);
            let arms = b.refs_record(&[then, Ref(crate::ir::NONE)]);
            b.emit(Tag::If, cond.0, arms, Ty::VOID, N);
        }
        match end {
            Tag::Return => b.emit(Tag::Return, zero.0, crate::ir::NONE, Ty::NEVER, N),
            _ => b.emit(end, lp.0.raw(), crate::ir::NONE, Ty::NEVER, N),
        };
        let then = b.close_block(arm, None, Ty::NEVER, N);
        let arms = b.refs_record(&[then, Ref(crate::ir::NONE)]);
        b.emit(Tag::If, cond.0, arms, Ty::VOID, N);
        b.emit(Tag::Continue, lp.0.raw(), crate::ir::NONE, Ty::NEVER, N);
        let body = b.close_block(body, None, Ty::VOID, N);
        let l = b.close_loop(lp, body, Ty::VOID, N);
        let root = b.close_block(root, None, Ty::VOID, N);
        let body = elaborated(b, root)?;
        assert_eq!(body.tags[dropped.0 as usize], Tag::Drop);
        let topo = Topology::new(&body);
        assert_eq!(
            leaves_loop(&body, &topo, dropped.0, l.0),
            leaves,
            "{end:?}, nested {nested}"
        );
    }
    Ok(())
}
