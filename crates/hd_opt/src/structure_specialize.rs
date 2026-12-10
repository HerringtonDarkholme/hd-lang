//! Closed-instance specialization of compiler-generated `Structure.walk`
//! traversals. The generator owns the traversal order, so copying one at a
//! closed call site preserves its semantics while making the concrete walker
//! and target visible to the ordinary instance pipeline.

use hd_base::{DefId, Hash128, SliceSort as _, StableHasher};
use hd_tir::inline::Site;
use hd_tir::ir::{
    Body, BodyKind, Callee, Coercion, LocalStores, NONE, Place, PlaceRoot, Proj, Ref, Tag,
};
use hd_types::{AdtId, Ty, TyData, TyList};

use crate::inline::{InlineEnv, InlineHint};

mod unused;

/// The generator facts needed by this pass, supplied by the driver so
/// `hd_opt` remains independent of `hd_structure`.
pub trait StructureEnv: InlineEnv {
    /// A compiler-supplied traversal, with the same generated family used
    /// by collection. User Structure implementations do not satisfy this.
    fn supplied_structure_walk(&self, callee: &Callee) -> Option<(Body, Hash128, TyList)>;

    /// Whether `def` is the hidden `walk` body emitted by `hd_structure`.
    fn generated_structure_walk(&self, def: DefId) -> bool;

    /// Whether `def` is the hidden `build` body emitted by `hd_structure`.
    fn generated_structure_build(&self, def: DefId) -> bool;

    /// Whether `def` is the hidden `describe` body emitted by `hd_structure`.
    fn generated_structure_describe(&self, def: DefId) -> bool;

    /// The compiler-known `std.meta.Describer` trait.
    fn describer_trait(&self) -> DefId;

    /// The compiler-known `std.meta.Walker` trait.
    fn walker_trait(&self) -> DefId;

    /// The compiler-known `std.meta.Source` trait.
    fn source_trait(&self) -> DefId;

    /// The data-only `Walker` hooks whose defaults bridge to the ordinary
    /// protocol.
    fn walker_data_variant(&self) -> DefId;
    fn walker_data_member(&self) -> DefId;

    /// A generated immutable handle factory, if `def` is one.
    fn generated_structure_handle(&self, def: DefId) -> Option<GeneratedHandle>;

    /// For a generated handle factory `def` at `args`: whether building its record
    /// runs no call, so a caller sees no effect of it, with the hash of
    /// the body that says so. A member's or variant's facts body runs
    /// user code (`annot.fact.read`), so a handle with one is not inert.
    fn inert_handle(&self, def: DefId, args: TyList) -> Option<(bool, Hash128)>;

    /// The code of generated field handle factory `def`'s getter at
    /// `args`, the closure its record's `hd_get` holds (`hd_structure`'s
    /// `new_field_handle`), as a body of its own whose one parameter is
    /// the borrowed target, and its hash. The record is immutable static
    /// data (`annot.handle.constants`), so `FieldRecord.get` through the
    /// handle always runs this code. `None` for any other `def`.
    fn field_getter(&self, def: DefId, args: TyList) -> Option<(Body, Hash128)>;

    /// The known `std.meta.FieldRecord.get` method.
    fn field_get(&self) -> DefId;

    /// The known `std.meta.VariantRecord.holds` method.
    fn variant_holds(&self) -> DefId;

    /// The declaration indices of `VariantRecord.info` and of
    /// `VariantInfo.index`: the place `v.info.index` of a variant's handle.
    fn variant_index_fields(&self) -> Option<[u32; 2]>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GeneratedHandle {
    Variant { variant: u32 },
    Field { variant: u32, field: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StructureAccessor {
    Get,
    Holds,
}

/// Specializes hooks in one shared concrete generated traversal. The caller
/// admission budget remains unchanged: an overbudget walk stays a call. Only
/// bounded individual hooks are copied here, through three fixed stages.
pub fn specialize_shared_walk(env: &dyn StructureEnv, body: &mut Body, hash: Hash128) -> Hash128 {
    if env.memo().is_none() {
        return hash;
    }
    let mut hashes = inline_data_walker_methods(env, body, true);
    hashes.extend(inline_walker_methods(env, body, true));
    hashes.extend(inline_always_methods(env, body, true));
    hashes.extend(fold_handle_accessors(env, body));
    hashes.extend(drop_unused_records(env, body));
    let mut key = StableHasher::new("shared-structure-walk-hooks-v1");
    key.hash(hash);
    for hash in hashes {
        key.hash(hash);
    }
    key.finish()
}

/// Deletes the generated handle records left unread once the caller's own
/// folds have run over its copies (`drop_unused_records`): a copied
/// derived method's `holds` that the walk's known variant decided. Returns
/// `hash`, extended by the handle bodies that decided it when the body
/// calls any. Linear in the body.
pub fn drop_unread_records(env: &dyn StructureEnv, body: &mut Body, hash: Hash128) -> Hash128 {
    if env.memo().is_none() {
        return hash;
    }
    let hashes = drop_unused_records(env, body);
    if hashes.is_empty() {
        return hash;
    }
    let mut key = StableHasher::new("unread-structure-records-v1");
    key.hash(hash);
    for hash in hashes {
        key.hash(hash);
    }
    key.finish()
}

/// Copies every closed generated `Structure.walk` call into `body`, after
/// substituting its concrete instance and reselecting trait implementations.
/// Open targets and custom `Structure` implementations never satisfy the
/// generator predicate and remain calls.
pub fn specialize_calls(env: &dyn StructureEnv, body: &mut Body, hash: Hash128) -> Hash128 {
    if env.memo().is_none() {
        return hash;
    }
    let mut sites = Vec::new();
    let mut hashes = Vec::new();
    for call in (0..body.len()).rev() {
        let Some(callee) = hd_tir::inline::known_call(body, call) else {
            continue;
        };
        let supplied = env.supplied_structure_walk(&callee);
        let (def, targs) = if let Some((copy, _, args)) = &supplied {
            (copy.item, *args)
        } else {
            match callee {
                Callee::Item { def, targs } => (def, targs),
                callee @ Callee::TraitMethod { .. } => {
                    let Some(target) = env.impl_target(&callee) else {
                        continue;
                    };
                    target
                }
            }
        };
        let walk = supplied.is_some() || env.generated_structure_walk(def);
        let build = env.generated_structure_build(def);
        let describe = env.generated_structure_describe(def);
        if (!walk && !build && !describe) || !closed(env, targs) {
            continue;
        }
        let instance = match supplied {
            Some((copy, hash, _)) => instantiate(env, copy, hash, def, targs),
            None => instance(env, def, targs, usize::MAX).map(|(copy, hash, _)| (copy, hash)),
        };
        let Some((mut copy, copy_hash)) = instance else {
            continue;
        };
        // A data walk first reaches Walker's default `data_*` bridge. Inline
        // those exact hooks before selecting the required `variant` and
        // `member` methods they call. Two bounded passes avoid turning recursive user methods
        // into an inlining fixpoint.
        let nested_hashes = if walk {
            let mut hashes = inline_data_walker_methods(env, &mut copy, false);
            hashes.extend(inline_walker_methods(env, &mut copy, false));
            hashes.extend(inline_always_methods(env, &mut copy, false));
            hashes.extend(fold_handle_accessors(env, &mut copy));
            hashes.extend(drop_unused_records(env, &mut copy));
            hashes
        } else if describe {
            // A describer's hooks see each member's type, never a value.
            let describer = env.describer_trait();
            inline_selected_methods(
                env,
                &mut copy,
                &|callee| matches!(callee, Callee::TraitMethod { trait_, .. } if *trait_ == describer),
            )
        } else {
            let mut hashes = inline_source_methods(env, &mut copy);
            // `Source.data_variant` and `data_member` default to the ordinary
            // hooks. A second bounded pass copies those selected concrete
            // hooks without opening recursive user code.
            hashes.extend(inline_source_methods(env, &mut copy));
            hashes
        };
        // `DeriveInstance` is a function for ownership but intentionally not
        // a general inline candidate. This pass has already applied the
        // narrower generated-walk and closed-instance guards.
        copy.kind = BodyKind::Fn;
        if !fits_call(env, body, call, &mut copy) {
            continue;
        }
        sites.push(Site {
            call,
            copy,
            by_value: 0,
            by_ref: 0,
            callee: false,
        });
        let mut site_key = StableHasher::new("structure-walk-site-v1");
        site_key.hash(copy_hash);
        for nested in nested_hashes {
            site_key.hash(nested);
        }
        hashes.push(site_key.finish());
    }
    let copied = hd_tir::inline::inline_calls(body, sites).unwrap_or_default();
    if !copied.contains(&true) {
        return hash;
    }
    let mut key = StableHasher::new("structure-walk-specialize-v1");
    key.hash(hash);
    for (_, copied_hash) in copied.iter().zip(hashes).filter(|(yes, _)| **yes) {
        key.hash(copied_hash);
    }
    key.finish()
}

fn inline_source_methods(env: &dyn StructureEnv, body: &mut Body) -> Vec<Hash128> {
    let source = env.source_trait();
    inline_selected_methods(
        env,
        body,
        &|callee| matches!(callee, Callee::TraitMethod { trait_, .. } if *trait_ == source),
    )
}

/// Replaces a data type's selected field handle `hd_get` with a direct
/// projection. Its sole variant is known to hold, so its `hd_holds` becomes
/// true as well. An enum's `hd_holds` becomes its own tag test, copied in
/// ([`tag_test`]). An enum's or union's `get` becomes a copy of the
/// handle's own getter ([`StructureEnv::field_getter`]): a test of the
/// target's tag, the member's place on a match, and the
/// `structure-variant-mismatch` panic otherwise, so the check stays where
/// a walker reads another variant. A read of a variant handle's
/// `info.index` becomes the index the factory is named for
/// ([`fold_variant_index`]). Returns the hashes of the getters copied.
///
/// The getter copy is LLVM's devirtualization of a call through a
/// function pointer loaded from a constant global (`GlobalOpt` and
/// `Evaluator` fold the load, the inliner copies the now direct callee):
/// the handle's record is static, so its `hd_get` is known.
///
/// cost: one pass over the body, then one splice of every test and copy
/// ([`hd_tir::inline::inline_calls`]); each distinct factory's getter is
/// built once and each copy is a fixed number of rows.
fn fold_handle_accessors(env: &dyn StructureEnv, body: &mut Body) -> Vec<Hash128> {
    let stores = LocalStores::new(body);
    fold_variant_index(env, body, &stores);
    let mut sites = Vec::new();
    let mut getters = Vec::new();
    let field_get = env.field_get();
    let variant_holds = env.variant_holds();
    for call in 0..body.len() {
        if body.tags[call] != Tag::Call {
            continue;
        }
        let Some(Callee::Item { def, .. }) = body.callee(call) else {
            continue;
        };
        let accessor = if def == field_get {
            StructureAccessor::Get
        } else if def == variant_holds {
            StructureAccessor::Holds
        } else {
            continue;
        };
        let record = body.record(body.data[call][1]).to_vec();
        let args = &record[..record.len().saturating_sub(3)];
        let Some(&handle_arg) = args.first() else {
            continue;
        };
        let Some(factory) = source_factory(body, &stores, handle_arg, 0) else {
            continue;
        };
        let Some((handle, factory)) = generated_factory(env, body, factory) else {
            continue;
        };
        match (accessor, handle, args) {
            (StructureAccessor::Get, GeneratedHandle::Field { field, .. }, [_, target]) => {
                let Some(target_ty) = target_of_ref(body, *target, env) else {
                    continue;
                };
                if !single_variant(env, target_ty) {
                    // The handle's variant is not a proof about `target`:
                    // user walkers may call `get` with another enum
                    // value, so the getter's own check is copied in.
                    getters.push((call, factory, *target));
                    continue;
                }
                let Some(words) = (Place {
                    root: PlaceRoot::Value(Ref(*target)),
                    proj: vec![Proj::Deref, Proj::Field(field)],
                })
                .words() else {
                    continue;
                };
                let place = body.push_record(&words);
                body.tags[call] = Tag::Ref;
                body.data[call] = [place, 0];
            }
            (StructureAccessor::Holds, GeneratedHandle::Variant { variant }, [_, target]) => {
                let Some(target_ty) = target_of_ref(body, *target, env) else {
                    continue;
                };
                if !single_variant(env, target_ty) {
                    // Each test reads only through its target reference,
                    // so it takes the argument itself (`Site::by_ref`,
                    // its second parameter).
                    if let Some((call, copy)) =
                        tag_test(body, call, [handle_arg, *target], target_ty, variant)
                    {
                        sites.push(Site {
                            call,
                            copy,
                            by_value: 0,
                            by_ref: 0b10,
                            callee: false,
                        });
                    }
                    continue;
                }
                let constant = u32::try_from(body.consts.len()).expect("constants");
                body.consts.push((Ty::BOOL, 1));
                let value = Ref::konst(constant).0;
                // Preserve the proved constant as an ordinary identity,
                // which the existing decision folder can propagate. A
                // manufactured equality hides this fact from that folder.
                let identity = body.push_record(&[Coercion::Identity as u32, NONE]);
                body.tags[call] = Tag::Coerce;
                body.data[call] = [value, identity];
            }
            // Other handle kinds and every arity except two stay calls.
            (StructureAccessor::Get, GeneratedHandle::Variant { .. }, _)
            | (StructureAccessor::Holds, GeneratedHandle::Field { .. }, _)
            | (_, _, [] | [_] | [_, _, _, ..]) => {}
        }
    }
    let mut built = hd_base::HashMap::<(DefId, TyList), Option<Body>>::default();
    let mut hashes = Vec::new();
    for (call, factory, target) in getters {
        let getter = built.entry(factory).or_insert_with(|| {
            let (getter, hash) = env.field_getter(factory.0, factory.1)?;
            hashes.push(hash);
            Some(getter)
        });
        let Some(getter) = getter.clone() else {
            continue;
        };
        if let Some(site) = getter_site(env, body, call, target, getter) {
            sites.push(site);
        }
    }
    // The splice takes its sites last call first, all in one pass over
    // the body.
    sites.sort_stable_by_key(|site| std::cmp::Reverse(site.call));
    let _ = hd_tir::inline::inline_calls(body, sites);
    hashes
}

/// The getter copy `getter` for `get` call `call` on `target`. The
/// getter never reads its record, so the call passes only the target,
/// which it reads only through, so the copy takes the argument itself
/// (`Site::by_ref`). The handle, then unread, goes with
/// `drop_unused_records`. `None`, the call unchanged, where the copy
/// does not fit the call's types.
fn getter_site(
    env: &dyn StructureEnv,
    body: &mut Body,
    call: usize,
    target: u32,
    mut getter: Body,
) -> Option<Site> {
    let before = body.data[call][1];
    let record = body.record(before);
    let footer = record.get(record.len().checked_sub(3)?..)?.to_vec();
    let mut words = vec![target];
    words.extend(footer);
    body.data[call][1] = body.push_record(&words);
    getter.kind = BodyKind::Fn;
    if !fits_call(env, body, call, &mut getter) {
        body.data[call][1] = before;
        return None;
    }
    Some(Site {
        call,
        copy: getter,
        by_value: 0,
        by_ref: 0b1,
        callee: false,
    })
}

/// Replaces each read of `v.info.index` through a generated variant
/// handle `v` (`structure handle V`) by the constant `V`: the factory for
/// variant `V` builds its record with `index: V` (`hd_structure`'s
/// `variant_info`), and the record is immutable static data
/// (`annot.handle.constants`). A walker that only reads the index (std
/// cmp's `VariantIndex`) then leaves the handle unread, and
/// `drop_unused_records` deletes its call. As LLVM's constant folding
/// of a load from a constant global's initializer. One pass over the
/// instructions; each place decodes in its own length.
fn fold_variant_index(env: &dyn StructureEnv, body: &mut Body, stores: &LocalStores) {
    let Some([info, index]) = env.variant_index_fields() else {
        return;
    };
    for i in 0..body.len() {
        if body.tags[i] != Tag::Read {
            continue;
        }
        let Some(place) = body.decode_place(body.data[i][0]) else {
            continue;
        };
        if place.proj != [Proj::Deref, Proj::Field(info), Proj::Field(index)] {
            continue;
        }
        let handle = match place.root {
            PlaceRoot::Local(l) => stores.unique(l.idx()),
            PlaceRoot::Value(Ref(v)) => Some(v),
            PlaceRoot::Global(..) | PlaceRoot::Ptr(_) => None,
        };
        let Some((GeneratedHandle::Variant { variant }, _)) = handle
            .and_then(|v| source_factory(body, stores, v, 0))
            .and_then(|call| generated_factory(env, body, call))
        else {
            continue;
        };
        let Ok(constant) = u32::try_from(body.consts.len()) else {
            return;
        };
        body.consts.push((body.ty[i], u64::from(variant)));
        let identity = body.push_record(&[Coercion::Identity as u32, NONE]);
        body.tags[i] = Tag::Coerce;
        body.data[i] = [Ref::konst(constant).0, identity];
    }
}

/// The body of a generated `hd_holds` for `variant` (`hd_structure`'s
/// `new_variant_handle`), at the types of the handle and target arguments
/// of `holds` call `call`: a match of the borrowed target's tag against
/// `variant`, which the known-constructor rewrite and the decision folder
/// see through. It never reads its handle parameter, whose binding
/// `drop_unused_records` deletes with the handle. `None` if the builder's
/// check refuses it.
fn tag_test(
    body: &Body,
    call: usize,
    [handle, target]: [u32; 2],
    target_ty: Ty,
    variant: u32,
) -> Option<(usize, Body)> {
    use hd_tir::ir::{ReadMode, TirBuilder, local_flags};
    let (handle_ty, target_ref) = (body.value_ty(handle)?, body.value_ty(target)?);
    let syn = body.syn[call];
    let mut b = TirBuilder::new(body.item, BodyKind::Fn);
    let whole = b.open_block();
    // The handle's binding goes and the target is substituted by its
    // argument, so neither name is shown; each borrows the first local's,
    // as a name the caller's rendering resolves.
    let name = *body.local_name.first()?;
    b.local(handle_ty, name, local_flags::PARAM, syn);
    let s = b.local(target_ref, name, local_flags::PARAM, syn);
    let source = b.get(s, target_ref, syn);
    let decision = b.open_block();
    let place = b.place(&Place {
        root: PlaceRoot::Value(source),
        proj: vec![Proj::Deref],
    });
    let value = b.emit(Tag::Read, place, ReadMode::Use as u32, target_ty, syn);
    let arm = |b: &mut TirBuilder, k: u32| {
        let m = b.open_block();
        b.emit(Tag::ToArm, k, NONE, Ty::NEVER, syn);
        b.close_block(m, None, Ty::NEVER, syn)
    };
    let (yes, no) = (arm(&mut b, 0), arm(&mut b, 1));
    let cases = b.refs_record(&[Ref(variant), yes, no]);
    b.emit(Tag::SwitchTag, value.0, cases, Ty::VOID, syn);
    let decision = b.close_block(decision, None, Ty::NEVER, syn);
    let answer = |b: &mut TirBuilder, bit: u64| {
        let m = b.open_block();
        let v = b.const_value(Ty::BOOL, bit);
        b.close_block(m, Some(v), Ty::BOOL, syn)
    };
    let (then, other) = (answer(&mut b, 1), answer(&mut b, 0));
    let arms = b.refs_record(&[decision, then, other]);
    let tested = b.emit(Tag::Match, source.0, arms, Ty::BOOL, syn);
    let root = b.close_block(whole, Some(tested), Ty::BOOL, syn);
    Some((call, b.finish(root, &[]).ok()?))
}

/// Deletes the generated handle records whose accessors all folded
/// ([`unused::drop_unused`]), when building them runs no call
/// ([`StructureEnv::inert_handle`]); returns the hashes of the handle
/// bodies that decided it. Each factory is asked once: linear in the
/// body and in the distinct factories it calls.
fn drop_unused_records(env: &dyn StructureEnv, body: &mut Body) -> Vec<Hash128> {
    let mut asked = hd_base::HashMap::<(DefId, TyList), bool>::default();
    let mut hashes = Vec::new();
    let mut inert = vec![false; body.len()];
    for (i, inert) in inert.iter_mut().enumerate() {
        if body.tags[i] != Tag::Call {
            continue;
        }
        let Some(Callee::Item { def, targs }) = body.callee(i) else {
            continue;
        };
        if env.generated_structure_handle(def).is_none() {
            continue;
        }
        *inert = *asked.entry((def, targs)).or_insert_with(|| {
            env.inert_handle(def, targs).is_some_and(|(inert, hash)| {
                hashes.push(hash);
                inert
            })
        });
    }
    unused::drop_unused(body, &|_, i| inert.get(i) == Some(&true));
    hashes
}

/// The generated handle factory call whose result `value` carries:
/// through a local stored once and value-preserving coercions, at most
/// eight links.
fn source_factory(body: &Body, stores: &LocalStores, value: u32, depth: u8) -> Option<usize> {
    if depth >= 8 || value & Ref::CONST_BIT != 0 {
        return None;
    }
    let instruction = value as usize;
    if body.tags.get(instruction) == Some(&Tag::Read)
        && let Some(local) = body.local_read(instruction)
    {
        let value = stores.unique(local.idx())?;
        return source_factory(body, stores, value, depth + 1);
    }
    // The default data hook weakens its handle reference before forwarding
    // it to the ordinary member hook. This coercion preserves the value, so
    // it preserves the generated-handle provenance too.
    if body.same_value_coercion(instruction) {
        return source_factory(body, stores, body.data[instruction][0], depth + 1);
    }
    (body.tags.get(instruction) == Some(&Tag::Call)).then_some(instruction)
}

/// The handle a generated factory call `call` builds, and the factory's
/// item and type arguments.
fn generated_factory(
    env: &dyn StructureEnv,
    body: &Body,
    call: usize,
) -> Option<(GeneratedHandle, (DefId, TyList))> {
    let Callee::Item { def, targs } =
        Callee::from_words(body.record(*body.data.get(call)?.first()?))?
    else {
        return None;
    };
    Some((env.generated_structure_handle(def)?, (def, targs)))
}

fn target_of_ref(body: &Body, value: u32, env: &dyn StructureEnv) -> Option<Ty> {
    let ty = body.value_ty(value)?;
    let pool = env.pool();
    let TyData::Ref { inner, .. } = pool.get(ty) else {
        return None;
    };
    Some(inner)
}

/// The result of the existing single-variant accessor proof. This is
/// conditional on actual generated-handle provenance, not its nominal type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessorProof {
    ReadOnly,
    True,
}

#[must_use]
pub fn generated_accessor_proof(
    env: &dyn StructureEnv,
    method: DefId,
    target: Ty,
) -> Option<AccessorProof> {
    if !single_variant(env, target) {
        return None;
    }
    if method == env.field_get() {
        Some(AccessorProof::ReadOnly)
    } else if method == env.variant_holds() {
        Some(AccessorProof::True)
    } else {
        None
    }
}

/// Both named data and compiler-supplied tuples have one proved variant.
/// Declared and anonymous sums retain their dynamic check until the active arm is known.
fn single_variant(env: &dyn StructureEnv, target: Ty) -> bool {
    match env.pool().get(target) {
        // ruled out: anonymous sums have cases, never product fields.
        TyData::Adt(AdtId::Declared(def), _) => !env.is_enum(def),
        TyData::Adt(AdtId::Product { .. }, _) => true,
        _ => false,
    }
}

/// Copies the selected concrete walker methods into one specialized walk.
/// These methods take `&mut self`, which deliberately keeps them out of the
/// general inliner; here the generated traversal and closed receiver prove
/// the narrower copy safe.
fn inline_walker_methods(env: &dyn StructureEnv, body: &mut Body, shared: bool) -> Vec<Hash128> {
    inline_selected_methods_with(
        env,
        body,
        shared,
        &|callee| matches!(callee, Callee::TraitMethod { trait_, .. } if *trait_ == env.walker_trait()),
    )
}

fn inline_data_walker_methods(
    env: &dyn StructureEnv,
    body: &mut Body,
    shared: bool,
) -> Vec<Hash128> {
    let variant = env.walker_data_variant();
    let member = env.walker_data_member();
    inline_selected_methods_with(
        env,
        body,
        shared,
        &|callee| matches!(callee, Callee::TraitMethod { method, .. } if *method == variant || *method == member),
    )
}

fn inline_always_methods(env: &dyn StructureEnv, body: &mut Body, shared: bool) -> Vec<Hash128> {
    inline_selected_methods_with(
        env,
        body,
        shared,
        &|callee| matches!(callee, Callee::TraitMethod { method, .. } if env.inline_hint(*method) == InlineHint::Always),
    )
}

fn inline_selected_methods(
    env: &dyn StructureEnv,
    body: &mut Body,
    selected: &dyn Fn(&Callee) -> bool,
) -> Vec<Hash128> {
    inline_selected_methods_with(env, body, false, selected)
}

fn inline_selected_methods_with(
    env: &dyn StructureEnv,
    body: &mut Body,
    shared: bool,
    selected: &dyn Fn(&Callee) -> bool,
) -> Vec<Hash128> {
    let mut sites = Vec::new();
    let mut hashes = Vec::new();
    // A shared generated instance is built once, rather than copied into
    // callers. Each hook copy still has the existing fixed metadata bound;
    // three fixed hook stages cost O(K^3*N), K<=1024, independent of callers.
    let mut remaining = if shared {
        0
    } else {
        let Some(remaining) = crate::inline::bounded_inline_metadata(body)
            .and_then(|used| (16 * crate::inline::AUTO_INLINE_LIMIT).checked_sub(used))
        else {
            return hashes;
        };
        remaining
    };
    for call in (0..body.len()).rev() {
        let Some(callee @ Callee::TraitMethod { .. }) = hd_tir::inline::known_call(body, call)
        else {
            continue;
        };
        if !selected(&callee) {
            continue;
        }
        let Some((def, args)) = env.impl_target(&callee) else {
            continue;
        };
        let budget = if shared { usize::MAX } else { remaining };
        let Some((mut copy, hash, left)) = instance(env, def, args, budget) else {
            continue;
        };
        copy.kind = BodyKind::Fn;
        if !fits_call(env, body, call, &mut copy) {
            continue;
        }
        if !shared {
            remaining = left;
        }
        sites.push(Site {
            call,
            copy,
            by_value: 0,
            by_ref: 0,
            callee: false,
        });
        hashes.push(hash);
    }
    let copied = hd_tir::inline::inline_calls(body, sites).unwrap_or_default();
    copied
        .iter()
        .zip(hashes)
        .filter_map(|(yes, hash)| (*yes).then_some(hash))
        .collect()
}

/// The general inliner's call-shape check, repeated here because this pass
/// deliberately bypasses only its candidate policy, never its type safety.
fn fits_call(env: &dyn StructureEnv, caller: &Body, call: usize, copy: &mut Body) -> bool {
    let pool = env.pool();
    let open = |ty: Ty| hd_mono::reveal(pool, env, ty);
    let fits = |got: Option<Ty>, want: Ty| {
        got.is_some_and(|got| got == want || got == Ty::NEVER || want == Ty::NEVER)
    };
    let record = caller.record(caller.data[call][1]);
    let args = &record[..record.len().saturating_sub(3)];
    let params: Vec<usize> = (0..copy.local_ty.len())
        .filter(|&local| copy.local_flags[local] & hd_tir::ir::local_flags::PARAM != 0)
        .collect();
    if params.len() != args.len() {
        return false;
    }
    for (&local, &arg) in params.iter().zip(args) {
        if arg == hd_tir::ir::NONE {
            continue;
        }
        let arg_ty = if arg & hd_tir::ir::Ref::CONST_BIT != 0 {
            caller
                .consts
                .get((arg & !hd_tir::ir::Ref::CONST_BIT) as usize)
                .map(|constant| constant.0)
        } else {
            caller.ty.get(arg as usize).copied()
        };
        let Some(arg_ty) = arg_ty.and_then(open) else {
            return false;
        };
        let want = copy.local_ty[local];
        if crate::inline::lends_by_kind(pool, arg_ty, want) {
            copy.local_ty[local] = arg_ty;
        } else if !fits(Some(arg_ty), want) {
            return false;
        }
    }
    let Some(&root) = copy.sub_root.first() else {
        return false;
    };
    let Some(&root_ty) = copy.ty.get(root as usize) else {
        return false;
    };
    fits(open(caller.ty[call]), root_ty)
}

fn closed(env: &dyn StructureEnv, args: TyList) -> bool {
    env.pool().list_items(args).iter().all(|&ty| {
        !env.pool().has_param(ty) && !env.pool().has_assoc(ty) && !env.pool().has_opaque(ty)
    })
}

fn instance(
    env: &dyn StructureEnv,
    def: DefId,
    args: TyList,
    budget: usize,
) -> Option<(Body, Hash128, usize)> {
    let (raw, hash) = env.checked_body(def)?;
    // Check metadata and the caller's remaining budget before decoding a
    // fresh copy. Each candidate is queried and priced once.
    let cost = crate::inline::bounded_inline_metadata(raw)?;
    let left = budget.checked_sub(cost)?;
    let hash = *hash;
    let copy = env.fresh_body(def)?;
    let (copy, hash) = instantiate(env, copy, hash, def, args)?;
    Some((copy, hash, left))
}

fn instantiate(
    env: &dyn StructureEnv,
    copy: Body,
    hash: Hash128,
    def: DefId,
    args: TyList,
) -> Option<(Body, Hash128)> {
    let pool = env.pool();
    let copy = hd_mono::instantiate(
        pool,
        env,
        def,
        args,
        std::borrow::Cow::Owned(copy),
        &|trait_, self_ty, targs| env.select_choice(trait_, self_ty, targs),
    );
    hd_mono::settled(pool, &copy, false).then_some((copy, hash))
}
