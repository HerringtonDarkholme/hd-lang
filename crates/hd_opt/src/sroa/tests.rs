use hd_base::{DefId, NodeIdx, Symbol};
use hd_tir::ir::{
    Body, BodyKind, Place, PlaceRoot, Proj, ReadMode, Tag, TirBuilder, local_flags, ref_word,
    verify,
};
use hd_types::{InternPool, Ty, TyData};

use super::{WORK, run};

const N: NodeIdx = NodeIdx::from_raw(1);

/// `k` copies of an inlined writer: `$x = 0; $p = &mut $x; *$p = *$p + 1`,
/// each over its own local, then the sum of the locals.
fn writers(pool: &InternPool, k: usize) -> Body {
    let reference = pool.intern_ty(&TyData::Ref {
        inner: Ty::I32,
        mutable: true,
        counted: false,
    });
    let mut b = TirBuilder::new(DefId::from_raw(3), BodyKind::Fn);
    let block = b.open_block();
    let mut sum = None;
    for _ in 0..k {
        let x = b.local(
            Ty::I32,
            Symbol::from_raw(0),
            local_flags::READ | local_flags::ASSIGNED | local_flags::MUTATED,
            N,
        );
        let p = b.local(reference, Symbol::from_raw(1), local_flags::READ, N);
        let zero = b.const_value(Ty::I32, 0);
        b.set(x, zero, N);
        let at = b.place(&Place::local(x));
        let r = b.emit(Tag::Ref, at, ref_word::MUT, reference, N);
        b.set(p, r, N);
        let through = b.place(&Place {
            root: PlaceRoot::Local(p),
            proj: vec![Proj::Deref],
        });
        let old = b.emit(Tag::Read, through, ReadMode::Use as u32, Ty::I32, N);
        let one = b.const_value(Ty::I32, 1);
        let new = b.prim(hd_tir::ir::PrimOp::Add as u32, &[old, one], Ty::I32, N);
        b.emit(Tag::Store, through, new.0, Ty::VOID, N);
        let value = b.get(x, hd_tir::ir::ReadMode::Copy, Ty::I32, N);
        sum = Some(match sum {
            None => value,
            Some(s) => b.prim(hd_tir::ir::PrimOp::Add as u32, &[s, value], Ty::I32, N),
        });
    }
    let root = b.close_block(block, sum, Ty::I32, N);
    // ruled out: every local is stored before it is read, in one block.
    b.finish(root, &[]).expect("the writers verify")
}

fn work_of(k: usize) -> (usize, Body) {
    let pool = InternPool::default();
    let mut body = writers(&pool, k);
    WORK.with(|w| w.set(0));
    assert_eq!(
        run(
            &mut body,
            &pool,
            &|_| true,
            super::ColdSpill::LowPressure,
            &|_| false
        ),
        Ok(true)
    );
    (WORK.with(std::cell::Cell::get), body)
}

#[test]
fn forwarded_writers_leave_no_address_and_the_work_is_linear() {
    let (small, body) = work_of(100);
    let (large, _) = work_of(1000);
    // No `Ref` and no binding is left: each `$x` lives in Wasm locals.
    assert_eq!(body.tags.iter().filter(|&&t| t == Tag::Ref).count(), 0);
    let through = (0..body.len())
        .filter(|&i| matches!(body.tags[i], Tag::Read | Tag::Store))
        .filter_map(|i| body.decode_place(body.data[i][0]))
        .filter(|p| p.proj.contains(&Proj::Deref))
        .count();
    assert_eq!(through, 0);
    assert_eq!(verify(&body), []);
    // Ten times the body, ten times the work, within rounding.
    assert!(
        small > 0 && large <= 11 * small,
        "work {small} then {large}"
    );
    assert!(large >= 9 * small, "work {small} then {large}");
}

/// Each address is used only on a conditional path. An additional call
/// on every iteration would keep all the scalarized fields live across it.
#[test]
fn only_an_isolated_cold_spill_passes_the_linear_pressure_check() -> Result<(), String> {
    use hd_tir::ir::{Callee, Providers};
    use hd_types::TyList;

    #[derive(Clone, Copy)]
    enum Case {
        Alone,
        HotCall,
        Intrinsic,
        Competing,
        Conditional,
        LaterCall,
    }
    let pool = InternPool::default();
    let reference = pool.intern_ty(&TyData::Ref {
        inner: Ty::I32,
        mutable: true,
        counted: false,
    });
    let measure = |n: usize, case: Case| -> Result<usize, String> {
        let mut b = TirBuilder::new(DefId::from_raw(3), BodyKind::Fn);
        let root = b.open_block();
        let pred = b.local(
            Ty::BOOL,
            Symbol::from_raw(0),
            local_flags::PARAM | local_flags::READ,
            N,
        );
        let cond = b.get(pred, ReadMode::Copy, Ty::BOOL, N);
        let zero = b.const_value(Ty::I32, 0);
        let mut locals = Vec::new();
        let width = if matches!(case, Case::Competing) {
            n
        } else {
            1
        };
        for _ in 0..width {
            let x = b.local(
                Ty::I32,
                Symbol::from_raw(1),
                local_flags::READ | local_flags::ASSIGNED | local_flags::MUTATED,
                N,
            );
            b.set(x, zero, N);
            locals.push(x);
        }
        let outer = matches!(case, Case::Conditional).then(|| b.open_block());
        let lp = b.open_loop();
        let block = b.open_block();
        let callee = |i| Callee::Item {
            def: DefId::from_raw(i),
            targs: TyList::EMPTY,
        };
        if matches!(case, Case::HotCall | Case::Intrinsic) {
            b.call(&callee(4), &[], Providers::None, Ty::VOID, N);
        }
        let arm = b.open_block();
        for &x in locals.iter().cycle().take(n) {
            let at = b.place(&Place::local(x));
            let r = b.emit(Tag::Ref, at, ref_word::MUT, reference, N);
            let binding = b.local(reference, Symbol::from_raw(2), local_flags::READ, N);
            b.set(binding, r, N);
            let arg = b.get(binding, ReadMode::Copy, reference, N);
            b.call(&callee(5), &[arg], Providers::None, Ty::VOID, N);
        }
        let then = b.close_block(arm, None, Ty::VOID, N);
        let other = b.open_block();
        let other = b.close_block(other, None, Ty::VOID, N);
        let arms = b.refs_record(&[then, other]);
        b.emit(Tag::If, cond.0, arms, Ty::VOID, N);
        let body = b.close_block(block, None, Ty::VOID, N);
        b.close_loop(lp, body, Ty::VOID, N);
        if let Some(outer) = outer {
            let yes = b.close_block(outer, None, Ty::VOID, N);
            let no = b.open_block();
            let no = b.close_block(no, None, Ty::VOID, N);
            let arms = b.refs_record(&[yes, no]);
            b.emit(Tag::If, cond.0, arms, Ty::VOID, N);
        }
        if matches!(case, Case::LaterCall) {
            let lp = b.open_loop();
            let block = b.open_block();
            let v = b.get(locals[0], ReadMode::Copy, Ty::I32, N);
            b.call(&callee(6), &[v], Providers::None, Ty::VOID, N);
            let body = b.close_block(block, None, Ty::VOID, N);
            b.close_loop(lp, body, Ty::VOID, N);
        }
        let root = b.close_block(root, None, Ty::VOID, N);
        let mut body = b
            .finish(root, &[])
            .map_err(|errors| format!("{errors:?}"))?;
        WORK.with(|w| w.set(0));
        run(
            &mut body,
            &pool,
            &|_| true,
            super::ColdSpill::LowPressure,
            &|def| matches!(case, Case::Intrinsic) && def == DefId::from_raw(4),
        )?;
        let copies = if matches!(case, Case::Alone | Case::Intrinsic) {
            n
        } else {
            0
        };
        assert_eq!(body.local_ty.len(), 1 + n + width + copies);
        assert_eq!(verify(&body), []);
        Ok(WORK.with(std::cell::Cell::get))
    };
    for case in [
        Case::Alone,
        Case::HotCall,
        Case::Intrinsic,
        Case::Competing,
        Case::Conditional,
        Case::LaterCall,
    ] {
        let small = measure(100, case)?;
        let large = measure(1000, case)?;
        assert!(small > 0 && large <= 11 * small, "{small} then {large}");
    }
    Ok(())
}
