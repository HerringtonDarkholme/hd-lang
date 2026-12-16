use hd_base::{DefId, NodeIdx, Symbol};
use hd_tir::ir::{
    Body, BodyKind, NONE, Place, PlaceRoot, Proj, ReadMode, Ref, Tag, TirBuilder, local_flags,
};
use hd_types::{InternPool, Ty};

use super::{WORK, run};

const N: NodeIdx = NodeIdx::from_raw(1);

/// What runs after the inlined `next()`'s value and before the match.
#[derive(Clone, Copy, PartialEq)]
enum After {
    /// Nothing: the match takes the `Scope` of the inlined body.
    Nothing,
    /// A loan on `&mut $i` begins before the inlined body and closes after
    /// it, in a block whose tail is the body's `Scope`: a call through a
    /// pointer, inlined, then inlined into its caller.
    LoanClose,
    /// The same block with a `Store` to `$i` in place of the close.
    Store,
    /// Nothing, and a `?` takes the value apart in place of the match:
    /// `$y = switch %s [.Some => payload, _ => 0]`.
    Question,
}

/// `k` copies of an inlined `next()` matched at once: a block that breaks
/// with `.None` when `$i >= 10` and else with `.Some($i)`, under a
/// `Scope`, then `match` binding `.Some`'s payload to `$y`.
fn matches(pool: &InternPool, k: usize) -> Body {
    matches_after(pool, k, After::Nothing)
}

/// [`matches`] with `after` between the inlined body and the match.
fn matches_after(pool: &InternPool, k: usize, after: After) -> Body {
    // The enum's type is opaque to the pass: any type not `void` stands in.
    let opt = Ty::BOOL;
    let unique = pool.intern_ty(&hd_types::TyData::Ref {
        inner: Ty::I32,
        mutable: true,
        counted: false,
    });
    let mut b = TirBuilder::new(DefId::from_raw(3), BodyKind::Fn);
    let root = b.open_block();
    let flags = local_flags::READ | local_flags::ASSIGNED;
    for _ in 0..k {
        let i = b.local(Ty::I32, Symbol::from_raw(0), flags, N);
        let y = b.local(Ty::I32, Symbol::from_raw(1), flags, N);
        let zero = b.const_value(Ty::I32, 0);
        b.set(i, zero, N);
        let wrap = matches!(after, After::LoanClose | After::Store).then(|| {
            let outer = b.open_block();
            let at = b.place(&Place {
                root: PlaceRoot::Local(i),
                proj: vec![],
            });
            let r = b.emit(Tag::Ref, at, 0, unique, N);
            let begin = b.emit(Tag::LoanBegin, r.0, 0, Ty::VOID, N);
            (outer, begin)
        });
        // The producer: its label is the next row, written once it closes.
        let label = u32::try_from(b.body().label_inst.len()).unwrap();
        b.body_mut().label_inst.push(NONE);
        let blk = b.open_block();
        let at = b.get(i, hd_tir::ir::ReadMode::Copy, Ty::I32, N);
        let ten = b.const_value(Ty::I32, 10);
        let done = b.prim(hd_tir::ir::PrimOp::Ge as u32, &[at, ten], Ty::BOOL, N);
        let taken = b.open_block();
        let none = b.refs_record(&[]);
        let nv0 = b.emit(Tag::NewVariant, 0, none, opt, N);
        b.emit(Tag::Break, label, nv0.0, Ty::NEVER, N);
        let taken = b.close_block(taken, None, Ty::NEVER, N);
        let arms = b.refs_record(&[taken, Ref(NONE)]);
        b.emit(Tag::If, done.0, arms, Ty::VOID, N);
        let v = b.get(i, hd_tir::ir::ReadMode::Copy, Ty::I32, N);
        let some = b.refs_record(&[v]);
        let nv1 = b.emit(Tag::NewVariant, 1, some, opt, N);
        b.emit(Tag::Break, label, nv1.0, Ty::NEVER, N);
        let blk = b.close_block(blk, None, opt, N);
        b.body_mut().label_inst[label as usize] = blk.0;
        let sm = b.open_scope();
        let mut s = b.close_scope(sm, blk, opt, N);
        if let Some((outer, begin)) = wrap {
            if after == After::LoanClose {
                b.emit(Tag::LoanClose, begin.0, NONE, Ty::VOID, N);
            } else {
                let one = b.const_value(Ty::I32, 1);
                b.set(i, one, N);
            }
            let outer = b.close_block(outer, Some(s), opt, N);
            let om = b.open_scope();
            s = b.close_scope(om, outer, opt, N);
        }
        if after == After::Question {
            let some = b.open_block();
            let payload = b.place(&Place {
                root: PlaceRoot::Value(s),
                proj: vec![Proj::Variant(1), Proj::Field(0)],
            });
            let r = b.emit(Tag::Read, payload, ReadMode::Use as u32, Ty::I32, N);
            let some = b.close_block(some, Some(r), Ty::I32, N);
            let other = b.open_block();
            let zero = b.const_value(Ty::I32, 0);
            let other = b.close_block(other, Some(zero), Ty::I32, N);
            let cases = b.refs_record(&[Ref(1), some, other]);
            let v = b.emit(Tag::SwitchTag, s.0, cases, Ty::I32, N);
            b.set(y, v, N);
            continue;
        }
        // Arm 0 (`.None`) and arm 1 (`.Some(y)`) do nothing.
        let a0 = b.open_block();
        let a0 = b.close_block(a0, None, Ty::VOID, N);
        let a1 = b.open_block();
        let a1 = b.close_block(a1, None, Ty::VOID, N);
        let dec = b.open_block();
        let c0 = b.open_block();
        b.emit(Tag::ToArm, 0, NONE, Ty::NEVER, N);
        let c0 = b.close_block(c0, None, Ty::NEVER, N);
        let c1 = b.open_block();
        let payload = b.place(&Place {
            root: PlaceRoot::Value(s),
            proj: vec![Proj::Variant(1), Proj::Field(0)],
        });
        let r = b.emit(Tag::Read, payload, ReadMode::Use as u32, Ty::I32, N);
        b.set(y, r, N);
        b.emit(Tag::ToArm, 1, NONE, Ty::NEVER, N);
        let c1 = b.close_block(c1, None, Ty::NEVER, N);
        let cases = b.refs_record(&[Ref(0), c0, Ref(1), c1, Ref(NONE)]);
        b.emit(Tag::SwitchTag, s.0, cases, Ty::NEVER, N);
        let dec = b.close_block(dec, None, Ty::NEVER, N);
        let blocks = b.refs_record(&[dec, a0, a1]);
        b.emit(Tag::Match, s.0, blocks, Ty::VOID, N);
    }
    let root = b.close_block(root, None, Ty::VOID, N);
    // ruled out: every local is stored before it is read, in one block.
    b.finish(root, &[]).expect("the matches build")
}

fn work_of(k: usize, after: After) -> (usize, Body) {
    let pool = InternPool::default();
    let mut body = matches_after(&pool, k, after);
    WORK.with(|w| w.set(0));
    assert_eq!(run(&mut body, &|_| true, Symbol::from_raw(2)), Ok(true));
    (WORK.with(std::cell::Cell::get), body)
}

#[test]
fn known_constructors_jump_to_their_arms_and_the_work_is_linear() {
    let (small, body) = work_of(100, After::Nothing);
    let (large, _) = work_of(1000, After::Nothing);
    // No match, switch or constructor is left: each exit stores `$y` and
    // jumps to its arm's landing.
    for tag in [Tag::Match, Tag::SwitchTag, Tag::NewVariant, Tag::ToArm] {
        assert_eq!(
            body.tags.iter().filter(|&&t| t == tag).count(),
            0,
            "{tag:?}"
        );
    }
    // Every label names a block, and every `Break` a label.
    assert!(body.label_inst.iter().all(|&l| (l as usize) < body.len()));
    // Ten times the body, ten times the work, within rounding.
    assert!(
        small > 0 && large <= 11 * small,
        "work {small} then {large}"
    );
}

/// A `?` on the inlined body is the match it stands for: each exit
/// stores its payload or takes the other arm, and nothing is left to
/// build or test, in work linear in the body.
#[test]
fn a_question_mark_on_known_constructors_jumps_to_its_arms() {
    let (small, body) = work_of(100, After::Question);
    let (large, _) = work_of(1000, After::Question);
    for tag in [Tag::Match, Tag::SwitchTag, Tag::NewVariant, Tag::ToArm] {
        assert_eq!(
            body.tags.iter().filter(|&&t| t == tag).count(),
            0,
            "{tag:?}"
        );
    }
    assert!(
        small > 0 && large <= 11 * small,
        "work {small} then {large}"
    );
}

/// A loan closed after the inlined body's value, before the match: each
/// exit that now jumps to its arm closes the loan on its way, and the
/// close the join's block ran after it goes with the join.
#[test]
fn an_exit_past_a_loan_close_runs_its_own_close() {
    let pool = InternPool::default();
    let mut body = matches_after(&pool, 1, After::LoanClose);
    assert_eq!(run(&mut body, &|_| true, Symbol::from_raw(2)), Ok(true));
    let count = |tag| body.tags.iter().filter(|&&t| t == tag).count();
    assert_eq!(count(Tag::Match), 0);
    // `.None`'s exit and `.Some`'s exit each close the one loan.
    assert_eq!(count(Tag::LoanClose), 2);
    for i in 0..body.len() {
        if body.tags[i] == Tag::LoanClose {
            assert_eq!(body.tags[body.data[i][0] as usize], Tag::LoanBegin);
        }
    }
}

/// Any other statement between the inlined body's value and the match
/// keeps the match: the exits would jump past it.
#[test]
fn an_exit_past_another_statement_keeps_the_match() {
    let pool = InternPool::default();
    let mut body = matches_after(&pool, 1, After::Store);
    assert_eq!(run(&mut body, &|_| true, Symbol::from_raw(2)), Ok(false));
    assert_eq!(body.tags.iter().filter(|&&t| t == Tag::Match).count(), 1);
}

#[test]
fn a_scrutinee_used_after_the_match_stays_built() {
    let pool = InternPool::default();
    let mut body = matches(&pool, 1);
    // A second use of the scrutinee: a `Store` of it into a fresh local.
    let s = (0..body.len())
        .find(|&i| body.tags[i] == Tag::Match)
        .map(|m| body.data[m][0])
        .unwrap();
    body.local_ty.push(body.ty[s as usize]);
    body.local_name.push(Symbol::from_raw(2));
    body.local_syn.push(N);
    body.local_flags
        .push(local_flags::READ | local_flags::ASSIGNED);
    let keep = hd_tir::ir::place::BARE_LOCAL | u32::try_from(body.local_ty.len() - 1).unwrap();
    let root = body.sub_root[0] as usize;
    let store = u32::try_from(body.len()).unwrap();
    body.tags.push(Tag::Store);
    body.data.push([keep, s]);
    body.ty.push(Ty::VOID);
    body.syn.push(N);
    let mut members = body.record(body.data[root][0]).to_vec();
    members.insert(members.len(), store);
    body.data[root][0] = body.push_record(&members);
    // The store comes after the root block in the columns; the pass only
    // counts uses, so it sees two uses and keeps the match.
    assert_eq!(run(&mut body, &|_| true, Symbol::from_raw(2)), Ok(false));
    assert_eq!(body.tags.iter().filter(|&&t| t == Tag::Match).count(), 1);
}

/// One wide decision with independently returning predecessors: both axes
/// grow together, so a per-exit scan of all cases would be quadratic.
fn wide_returning_constructor_match(width: u32) -> Body {
    let mut b = TirBuilder::new(DefId::from_raw(91), BodyKind::Fn);
    let root = b.open_block();
    let input = b.local(Ty::I32, Symbol::NONE, local_flags::PARAM, N);
    let label = u32::try_from(b.body().label_inst.len()).unwrap();
    b.body_mut().label_inst.push(NONE);
    let producer = b.open_block();
    for variant in 0..width {
        let branch = if variant + 1 == width {
            None
        } else {
            let read = b.get(input, ReadMode::Copy, Ty::I32, N);
            let key = b.const_value(Ty::I32, u64::from(variant));
            let cond = b.prim(hd_tir::ir::PrimOp::Eq as u32, &[read, key], Ty::BOOL, N);
            Some((cond, b.open_block()))
        };
        let empty = b.refs_record(&[]);
        let value = b.emit(Tag::NewVariant, variant, empty, Ty::BOOL, N);
        b.emit(Tag::Break, label, value.0, Ty::NEVER, N);
        if let Some((cond, branch)) = branch {
            let branch = b.close_block(branch, None, Ty::NEVER, N);
            let arms = b.refs_record(&[branch, Ref(NONE)]);
            b.emit(Tag::If, cond.0, arms, Ty::VOID, N);
        }
    }
    let producer = b.close_block(producer, None, Ty::BOOL, N);
    b.body_mut().label_inst[label as usize] = producer.0;
    let scope = b.open_scope();
    let value = b.close_scope(scope, producer, Ty::BOOL, N);
    let mut arms = Vec::new();
    for _ in 0..width {
        let arm = b.open_block();
        arms.push(b.close_block(arm, None, Ty::VOID, N));
    }
    let decision = b.open_block();
    let mut cases = Vec::new();
    for variant in 0..width {
        let leaf = b.open_block();
        b.emit(Tag::ToArm, variant, NONE, Ty::NEVER, N);
        let leaf = b.close_block(leaf, None, Ty::NEVER, N);
        cases.extend([variant, leaf.0]);
    }
    cases.push(NONE);
    let cases = b.body_mut().push_record(&cases);
    b.emit(Tag::SwitchTag, value.0, cases, Ty::NEVER, N);
    let decision = b.close_block(decision, None, Ty::NEVER, N);
    let mut blocks = vec![decision];
    blocks.extend(arms);
    let blocks = b.refs_record(&blocks);
    b.emit(Tag::Match, value.0, blocks, Ty::VOID, N);
    let root = b.close_block(root, None, Ty::VOID, N);
    // As in matches_after, the enum's identity is opaque to this pass.
    // ruled out: this generated valid-IR fixture must finish; a builder error fails the test.
    b.finish(root, &[]).expect("wide returning predecessors")
}

#[test]
fn wide_cases_and_returning_edges_have_linear_counted_work() {
    let mut previous = None;
    for width in [100, 1000] {
        let mut body = wide_returning_constructor_match(width);
        WORK.with(|w| w.set(0));
        assert_eq!(run(&mut body, &|_| true, Symbol::NONE), Ok(true));
        let work = WORK.with(std::cell::Cell::get);
        assert!(work > 0);
        assert!(!body.tags.contains(&Tag::Match));
        assert!(!body.tags.contains(&Tag::SwitchTag));
        assert!(!body.tags.contains(&Tag::NewVariant));
        if let Some(old) = previous {
            assert!(work <= 11 * old, "wide cases/edges {old} -> {work}");
        }
        previous = Some(work);
    }
}
