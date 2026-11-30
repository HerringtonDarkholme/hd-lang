//! The verifier's missing-release check reads which parts of a value
//! every path took (#2513): a part taken on one path only still holds its
//! count on the other, as rustc's `MaybeInitializedPlaces` keeps it. The
//! body is the shape known-null left before 18911142c8: a field moved on
//! one branch only, the other field moved after, and no drop of the rest.

use super::{Balance, Topology};
use crate::ir::{
    Body, BodyKind, Callee, Place, PlaceRoot, Proj, Providers, ReadMode, Ref, Tag, TirBuilder,
    TirSink as _, local_flags,
};
use crate::own::tests::Cx;
use hd_base::{DefId, LocalId, NodeIdx, Symbol};
use hd_types::{Ty, TyList};

/// A struct of two `string` fields.
const PAIR: Ty = Ty(1_000_100);

/// [`Cx`], with `PAIR` counted and its two fields as its parts.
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
            ty == PAIR || crate::own::OwnCx::counted(&Cx, ty)
        }
        fn parts(&self, ty: Ty, _: Option<u32>, out: &mut Vec<Ty>) -> bool {
            out.clear();
            out.extend([Ty::STRING, Ty::STRING]);
            ty == PAIR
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
