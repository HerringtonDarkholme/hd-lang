use super::*;
use hd_base::LocalId;
use hd_tir::ir::{Ref, ref_word};

fn element(b: &mut TirBuilder, root: LocalId, index: Ref, deref: bool) -> u32 {
    let mut proj = Vec::new();
    if deref {
        proj.push(Proj::Deref);
    }
    proj.push(Proj::Elem(index));
    b.place(&Place {
        root: PlaceRoot::Local(root),
        proj,
    })
}

fn store(b: &mut TirBuilder, root: LocalId, index: Ref, value: Ref, deref: bool) {
    let p = element(b, root, index, deref);
    b.emit(Tag::Store, p, value.0, Ty::VOID, AT);
}

fn read(b: &mut TirBuilder, root: LocalId, index: Ref, deref: bool) {
    let p = element(b, root, index, deref);
    b.emit(Tag::Read, p, ReadMode::Copy as u32, Ty::I32, AT);
}

fn keeps_read(
    build: impl FnOnce(&mut TirBuilder, LocalId, LocalId, LocalId, LocalId),
) -> Result<(), String> {
    let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
    let root = b.open_block();
    let xs = b.local(LIST, Symbol::NONE, local_flags::PARAM, AT);
    let index = b.local(
        super::super::super::super::usize_ty(),
        Symbol::NONE,
        local_flags::PARAM,
        AT,
    );
    let value = b.local(Ty::I32, Symbol::NONE, local_flags::PARAM, AT);
    let replacement = b.local(LIST, Symbol::NONE, local_flags::PARAM, AT);
    build(&mut b, xs, index, value, replacement);
    let root = b.close_block(root, None, Ty::VOID, AT);
    let mut b = b
        .finish_tolerating(root, &[], &[22])
        .map_err(|e| format!("{e:?}"))?;
    for i in 0..b.len() {
        if b.tags[i] == Tag::Read
            && let Some(p) = b.decode_place(b.data[i][0])
            && matches!(p.proj.last(), Some(Proj::Elem(_)))
        {
            b.uncheck_elem(i, p.proj.len() - 1);
        }
    }
    structurally_valid(&b);
    run(&mut b, &Facts)?;
    assert_eq!(element_reads(&b), 1);
    structurally_valid(&b);
    Ok(())
}

#[test]
fn an_old_ssa_index_is_not_the_reassigned_local() -> Result<(), String> {
    keeps_read(|b, xs, index, value, _| {
        let ty = super::super::super::super::usize_ty();
        let old = b.get(index, ty, AT);
        let one = b.const_value(ty, 1);
        b.set(index, one, AT);
        let value = b.get(value, Ty::I32, AT);
        // The store occurs AFTER the assignment but uses the older SSA read.
        store(b, xs, old, value, false);
        let current = b.get(index, ty, AT);
        read(b, xs, current, false);
    })
}

#[test]
fn an_old_pointer_copy_keeps_its_definition_time_origin() -> Result<(), String> {
    keeps_read(|b, _, index, value, _| {
        let pointer = Ty(9001);
        let left = b.local(pointer, Symbol::NONE, local_flags::PARAM, AT);
        let right = b.local(pointer, Symbol::NONE, local_flags::PARAM, AT);
        let current = b.local(pointer, Symbol::NONE, 0, AT);
        let old = b.local(pointer, Symbol::NONE, 0, AT);
        let p = b.get(left, pointer, AT);
        b.set(current, p, AT);
        let p = b.get(current, pointer, AT);
        b.set(old, p, AT);
        let q = b.get(right, pointer, AT);
        b.set(current, q, AT);
        let ix = b.get(index, super::super::super::super::usize_ty(), AT);
        let value = b.get(value, Ty::I32, AT);
        store(b, old, ix, value, true);
        read(b, current, ix, true);
    })
}

#[test]
fn a_store_in_one_arm_does_not_dominate_a_read_after_the_branch() -> Result<(), String> {
    keeps_read(|b, xs, index, value, _| {
        let condition = b.local(Ty::BOOL, Symbol::NONE, local_flags::PARAM, AT);
        let condition = b.get(condition, Ty::BOOL, AT);
        let ix = b.get(index, super::super::super::super::usize_ty(), AT);
        let value = b.get(value, Ty::I32, AT);
        let yes = b.open_block();
        store(b, xs, ix, value, false);
        let yes = b.close_block(yes, None, Ty::VOID, AT);
        let no = b.open_block();
        let no = b.close_block(no, None, Ty::VOID, AT);
        let arms = b.refs_record(&[yes, no]);
        b.emit(Tag::If, condition.0, arms, Ty::VOID, AT);
        read(b, xs, ix, false);
    })
}

#[test]
fn a_store_outside_a_loop_does_not_seed_its_body() -> Result<(), String> {
    keeps_read(|b, xs, index, value, _| {
        let ix = b.get(index, super::super::super::super::usize_ty(), AT);
        let value = b.get(value, Ty::I32, AT);
        store(b, xs, ix, value, false);
        let lp = b.open_loop();
        let body = b.open_block();
        read(b, xs, ix, false);
        b.emit(Tag::Break, lp.0.raw(), NONE, Ty::NEVER, AT);
        let body = b.close_block(body, None, Ty::NEVER, AT);
        b.close_loop(lp, body, Ty::VOID, AT);
    })
}

#[test]
fn each_loan_boundary_invalidates_the_stored_value() -> Result<(), String> {
    enum Boundary {
        Begin,
        Close,
        End,
    }
    for marker in [Boundary::Begin, Boundary::Close, Boundary::End] {
        keeps_read(|b, xs, index, value, _| {
            let reference = Ty(9004);
            let loan = b.local(reference, Symbol::NONE, 0, AT);
            let site = b.emit(
                Tag::Ref,
                value.raw() | place::BARE_LOCAL,
                ref_word::LOCAL,
                reference,
                AT,
            );
            b.set(loan, site, AT);
            let ix = b.get(index, super::super::super::super::usize_ty(), AT);
            let value = b.get(value, Ty::I32, AT);
            let close = match marker {
                Boundary::Begin => {
                    store(b, xs, ix, value, false);
                    Some(b.emit(Tag::LoanBegin, site.0, 0, Ty::VOID, AT))
                }
                Boundary::Close => {
                    let begin = b.emit(Tag::LoanBegin, site.0, 0, Ty::VOID, AT);
                    store(b, xs, ix, value, false);
                    b.emit(Tag::LoanClose, begin.0, NONE, Ty::VOID, AT);
                    None
                }
                Boundary::End => {
                    store(b, xs, ix, value, false);
                    b.emit(
                        Tag::LoanEnd,
                        loan.raw() | place::BARE_LOCAL,
                        NONE,
                        Ty::VOID,
                        AT,
                    );
                    None
                }
            };
            read(b, xs, ix, false);
            if let Some(begin) = close {
                b.emit(Tag::LoanClose, begin.0, NONE, Ty::VOID, AT);
            }
        })?;
    }
    Ok(())
}

#[test]
fn another_index_may_alias_the_stored_element() -> Result<(), String> {
    keeps_read(|b, xs, index, value, _| {
        let ty = super::super::super::super::usize_ty();
        let ix = b.get(index, ty, AT);
        let value = b.get(value, Ty::I32, AT);
        store(b, xs, ix, value, false);
        // An arbitrary index parameter may equal this distinct constant operand.
        let other = b.const_value(ty, 1);
        let replacement = b.const_value(Ty::I32, 9);
        store(b, xs, other, replacement, false);
        read(b, xs, ix, false);
    })
}

#[test]
fn replacing_the_container_invalidates_its_stored_value() -> Result<(), String> {
    keeps_read(|b, xs, index, value, replacement| {
        let ix = b.get(index, super::super::super::super::usize_ty(), AT);
        let value = b.get(value, Ty::I32, AT);
        store(b, xs, ix, value, false);
        let replacement = b.get(replacement, LIST, AT);
        b.set(xs, replacement, AT);
        read(b, xs, ix, false);
    })
}
