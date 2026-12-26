use hd_base::NodeIdx;
use hd_tir::ir::{Body, NONE, Phase, PrimOp, ReadMode, Ref, Tag, place};
use hd_types::{Prim, Ty};

fn record(b: &mut Body, words: &[u32]) -> u32 {
    let at = u32::try_from(b.extra.len()).unwrap();
    b.extra.push(u32::try_from(words.len()).unwrap());
    b.extra.extend_from_slice(words);
    at
}

fn inst(b: &mut Body, tag: Tag, a: u32, w: u32, ty: Ty) -> u32 {
    let i = u32::try_from(b.len()).unwrap();
    b.tags.push(tag);
    b.data.push([a, w]);
    b.ty.push(ty);
    b.syn.push(NodeIdx::NONE);
    i
}

fn block(b: &mut Body, items: &[u32], tail: u32, ty: Ty) -> u32 {
    let list = record(b, items);
    inst(b, Tag::Block, list, tail, ty)
}

/// The landing arm breaks either to the value join (5) or to its own
/// void landing. The other value flows through a constant-tail Scope.
/// An extra wrapper models the value destination of an inlined body.
fn transform(_: &hd_wasm::Input<'_>, path: &str, original: &Body) -> Option<Body> {
    let name = path.rsplit('/').next()?;
    let (nested, fallback) = match name {
        "landing_plain_zero" => (false, 0),
        "landing_plain_nonzero" => (false, 7),
        "landing_nested_zero" => (true, 0),
        "landing_nested_nonzero" => (true, 7),
        _ => return None,
    };
    let mut b = Body::new(original.item, original.kind);
    b.phase = Phase::Lowered;
    b.local_ty.clone_from(&original.local_ty);
    b.local_name.clone_from(&original.local_name);
    b.local_syn.clone_from(&original.local_syn);
    b.local_flags.clone_from(&original.local_flags);
    b.sub_params.clone_from(&original.sub_params);
    b.sub_flags.clone_from(&original.sub_flags);
    b.consts = vec![
        (Ty::prim(Prim::Usize), 0),
        (Ty::prim(Prim::Usize), 5),
        (Ty::prim(Prim::Usize), fallback),
    ];
    let zero = Ref::konst(0).0;
    let five = Ref::konst(1).0;
    let fallback = Ref::konst(2).0;
    let n = inst(
        &mut b,
        Tag::Read,
        place::BARE_LOCAL,
        ReadMode::Copy as u32,
        Ty::prim(Prim::Usize),
    );
    let operands = record(&mut b, &[n, zero]);
    let cond = inst(&mut b, Tag::Prim, PrimOp::Eq as u32, operands, Ty::BOOL);
    let take = inst(&mut b, Tag::Break, 0, five, Ty::NEVER);
    let yes = block(&mut b, &[take], NONE, Ty::VOID);
    let skip = inst(&mut b, Tag::Break, 1, NONE, Ty::NEVER);
    let no = block(&mut b, &[skip], NONE, Ty::VOID);
    let arms = record(&mut b, &[yes, no]);
    let branch = inst(&mut b, Tag::If, cond, arms, Ty::VOID);
    let landing = block(&mut b, &[n, cond, yes, no, branch], NONE, Ty::VOID);
    let suites = record(&mut b, &[]);
    let first = inst(&mut b, Tag::Scope, landing, suites, Ty::VOID);
    let last = block(&mut b, &[], fallback, Ty::prim(Prim::Usize));
    let tail = inst(&mut b, Tag::Scope, last, suites, Ty::prim(Prim::Usize));
    let join = block(
        &mut b,
        &[landing, first, last, tail],
        tail,
        Ty::prim(Prim::Usize),
    );
    b.label_inst = vec![join, landing];
    let scope = inst(&mut b, Tag::Scope, join, suites, Ty::prim(Prim::Usize));
    let result = if nested {
        let exit = inst(&mut b, Tag::Break, 2, scope, Ty::NEVER);
        let wrapper = block(&mut b, &[join, scope, exit], NONE, Ty::prim(Prim::Usize));
        b.label_inst.push(wrapper);
        let nested_value = inst(&mut b, Tag::Scope, wrapper, suites, Ty::prim(Prim::Usize));
        block(
            &mut b,
            &[wrapper, nested_value],
            nested_value,
            Ty::prim(Prim::Usize),
        )
    } else {
        block(&mut b, &[join, scope], scope, Ty::prim(Prim::Usize))
    };
    b.sub_root.push(result);
    let errors = hd_tir::ir::verify(&b);
    assert!(errors.is_empty(), "{name}: {errors:?}");
    Some(b)
}

pub fn view(
    name: &str,
    build: hd_testkit::stages::Build,
    p: &hd_testkit::stages::Program,
) -> Option<String> {
    if p.text
        .contains("# Hand-built enum reference place fixture (#2441).")
    {
        hd_wasm::testing::emit::with_body_transform(enum_reference_place, || {
            hd_testkit::stages::view(name, build, p)
        })
    } else if p
        .text
        .contains("# Hand-built bodyless closure-to-fn fixture (#2441).")
    {
        hd_wasm::testing::emit::with_body_transform(bodyless_closure_to_fn, || {
            hd_testkit::stages::view(name, build, p)
        })
    } else if p
        .text
        .contains("# Hand-built borrowed value-place fixture (#2441).")
    {
        hd_wasm::testing::emit::with_body_transform(borrowed_place, || {
            hd_testkit::stages::view(name, build, p)
        })
    } else if p
        .text
        .contains("# Hand-built emitter value-block fixture (#2373).")
    {
        hd_wasm::testing::emit::with_body_transform(transform, || {
            hd_testkit::stages::view(name, build, p)
        })
    } else {
        hd_testkit::stages::view(name, build, p)
    }
}

/// The sole variant's pointer field followed by its referent's field.
/// This is the source match with its intermediate payload binding folded.
fn enum_reference_place(_: &hd_wasm::Input<'_>, path: &str, original: &Body) -> Option<Body> {
    if !path.ends_with("/read_wrapped") {
        return None;
    }
    let mut b = Body::new(original.item, original.kind);
    b.phase = Phase::Lowered;
    b.local_ty.clone_from(&original.local_ty);
    b.local_name.clone_from(&original.local_name);
    b.local_syn.clone_from(&original.local_syn);
    b.local_flags.clone_from(&original.local_flags);
    b.sub_params.clone_from(&original.sub_params);
    b.sub_flags.clone_from(&original.sub_flags);
    let place = record(
        &mut b,
        &[
            place::ROOT_LOCAL,
            0,
            place::PROJ_DEREF,
            place::PROJ_VARIANT,
            place::PROJ_FIELD,
            place::PROJ_DEREF,
            place::PROJ_FIELD,
        ],
    );
    let read = inst(&mut b, Tag::Read, place, ReadMode::Copy as u32, Ty::I32);
    let root = block(&mut b, &[read], read, Ty::I32);
    b.sub_root.push(root);
    let errors = hd_tir::ir::verify(&b);
    assert!(errors.is_empty(), "{errors:?}");
    Some(b)
}

/// Equivalent lowered Read/Field forms: the borrowed field aliases the
/// tuple's locals, without a second set of locals or copy instructions.
fn borrowed_place(_: &hd_wasm::Input<'_>, path: &str, original: &Body) -> Option<Body> {
    if !path.ends_with("/borrow_field") {
        return None;
    }
    let mut b = Body::new(original.item, original.kind);
    b.phase = Phase::Lowered;
    b.local_ty.clone_from(&original.local_ty);
    b.local_name.clone_from(&original.local_name);
    b.local_syn.clone_from(&original.local_syn);
    b.local_flags.clone_from(&original.local_flags);
    b.sub_params.clone_from(&original.sub_params);
    b.sub_flags.clone_from(&original.sub_flags);
    let pair_ty = b.local_ty[0];
    let whole = inst(
        &mut b,
        Tag::Read,
        place::BARE_LOCAL,
        ReadMode::Borrow as u32,
        pair_ty,
    );
    let p = record(&mut b, &[place::ROOT_VALUE, whole, place::PROJ_FIELD]);
    let field = inst(&mut b, Tag::Read, p, ReadMode::Borrow as u32, Ty::I32);
    let root = block(&mut b, &[whole, field], field, Ty::I32);
    b.sub_root.push(root);
    let errors = hd_tir::ir::verify(&b);
    assert!(errors.is_empty(), "{errors:?}");
    Some(b)
}

/// An unavailable closure image keeps the signature's function-value layout.
/// Build the internal own-type-to-Fn coercion with real declaration metadata;
/// checked hd cannot name a closure type whose capture body is unavailable.
fn bodyless_closure_to_fn(input: &hd_wasm::Input<'_>, path: &str, original: &Body) -> Option<Body> {
    if !path.ends_with("/erase") {
        return None;
    }
    let signature = original.local_ty[0];
    let closure = input.pool.intern_ty(&hd_types::TyData::Closure {
        item: original.item,
        sub: 1,
        args: hd_types::TyList::EMPTY,
        sig: signature,
        captures: hd_types::TyList::EMPTY,
        writes: false,
    });
    let mut b = Body::new(original.item, original.kind);
    b.phase = Phase::Lowered;
    b.local_ty.clone_from(&original.local_ty);
    b.local_ty[0] = closure;
    b.local_name.clone_from(&original.local_name);
    b.local_syn.clone_from(&original.local_syn);
    b.local_flags.clone_from(&original.local_flags);
    b.sub_params.clone_from(&original.sub_params);
    b.sub_flags.clone_from(&original.sub_flags);
    let read = inst(
        &mut b,
        Tag::Read,
        place::BARE_LOCAL,
        ReadMode::Move as u32,
        closure,
    );
    let evidence = record(&mut b, &[hd_tir::ir::Coercion::ClosureToFn as u32, NONE]);
    let coerced = inst(&mut b, Tag::Coerce, read, evidence, signature);
    let root = block(&mut b, &[read, coerced], coerced, signature);
    b.sub_root.push(root);
    let errors = hd_tir::ir::verify(&b);
    assert!(errors.is_empty(), "{errors:?}");
    Some(b)
}
