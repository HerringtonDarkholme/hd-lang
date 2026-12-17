//! Closed-instance specialization of compiler-generated `Structure`
//! traversals. The generator owns the traversal order, so copying one at a
//! closed call site preserves its semantics while making the concrete walker
//! and target visible to the ordinary instance pipeline.

use hd_base::{DefId, Hash128, StableHasher};
use hd_tir::inline::Site;
use hd_tir::ir::{Body, BodyKind, Callee, Tag};
use hd_types::{Ty, TyList};

use crate::fact_specialize::FactEnv;
use crate::inline::{InlineEnv, InlineHint};

mod ordered;

/// The operation selected by collection for a supplied body.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Traversal {
    Walk,
    Build,
    Describe,
}

/// The generator facts needed by this pass, supplied by the driver so
/// `hd_opt` remains independent of `hd_structure`.
pub trait StructureEnv: InlineEnv {
    /// An inherent operation on the standard member directory or its list.
    fn directory_method(&self, def: DefId, name: &str, receiver: Ty) -> bool;
    /// The Index trait method.
    fn index_method(&self) -> DefId;
    /// Whether a constructed variant needs no cleanup.
    fn inert_variant(&self, body: &Body, i: usize) -> bool;
    /// The private template selected by collection for a closed receiver.
    fn private_template(&self, callee: &Callee) -> Option<(DefId, TyList)>;
    /// The selected Source operation.
    fn source_method(&self, method: DefId, name: &str) -> bool;
    /// `Iterable.into_iter` and `Iterator.next`.
    fn list_iteration(&self) -> (DefId, DefId);
    /// The dense supplied traversal with its proven source cursor.
    fn counted_build(
        &self,
        method: DefId,
        args: TyList,
        cursor: u32,
        sequential: bool,
        subject: Option<u32>,
    ) -> Option<Body>;
    /// A compiler-supplied traversal, with the same generated family used
    /// by collection. User Structure implementations do not satisfy this.
    fn supplied_traversal(
        &self,
        origin: DefId,
        callee: &Callee,
    ) -> Option<(Body, Hash128, TyList, Traversal)>;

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
    /// runs only discardable calls, with a digest of
    /// the body that says so. A member's or variant's facts body runs
    /// user code (`annot.fact.read`), so a handle with one is not inert.
    fn inert_handle(&self, def: DefId, args: TyList) -> Option<(bool, Hash128)>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GeneratedHandle {
    Variant { variant: u32 },
    Field { variant: u32, field: u32 },
}

/// Specializes hooks in one shared concrete generated traversal. The caller
/// admission budget remains unchanged: an overbudget walk stays a call. Only
/// bounded individual hooks are copied here, through four fixed stages.
pub fn specialize_shared_walk(env: &dyn FactEnv, body: &mut Body, hash: Hash128) -> Hash128 {
    if env.memo().is_none() {
        return hash;
    }
    let mut hashes = inline_data_walker_methods(env, body, Phase::Shared);
    hashes.extend(inline_walker_methods(env, body, Phase::Shared));
    hashes.extend(inline_always_methods(env, body, Phase::Shared));
    hashes.extend(inline_selected_methods_with(
        env,
        body,
        Phase::Hook,
        &|_| true,
    ));
    hashes.extend(drop_unused_records(env, body));
    let mut key = StableHasher::new("shared-structure-walk-hooks-v1");
    key.hash(hash);
    for hash in hashes {
        key.hash(hash);
    }
    key.finish()
}

/// Resolve the shared build's two Source bridge layers only for a
/// counted source. Dynamic keyed readers retain their shared dispatch.
pub fn specialize_shared_build(env: &dyn FactEnv, body: &mut Body, hash: Hash128) -> Hash128 {
    if env.memo().is_none() {
        return hash;
    }
    let Some((_, proof)) = source_cursor(env, body) else {
        return hash;
    };
    let mut hashes = inline_source_methods(env, body, Phase::Counted);
    hashes.extend(inline_source_methods(env, body, Phase::Counted));
    hashes.extend(inline_selected_methods_with(
        env,
        body,
        Phase::Hook,
        &|_| true,
    ));
    let mut key = StableHasher::new("shared-structure-build-hooks-v1");
    key.hash(proof);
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

/// Copies closed generated walks, builds and descriptions into `body` after
/// substituting its concrete instance and reselecting trait implementations.
/// Open targets and custom `Structure` implementations never satisfy the
/// generator predicate and remain calls.
pub fn specialize_calls(env: &dyn FactEnv, body: &mut Body, hash: Hash128) -> Hash128 {
    specialize(env, body, hash, true)
}

// Cost: one extra level, never a fixpoint. A nested copy cannot
// request its own nested expansion, even for recursive derives.
fn specialize(env: &dyn FactEnv, body: &mut Body, hash: Hash128, allow_nested: bool) -> Hash128 {
    if env.memo().is_none() {
        return hash;
    }
    let mut sites = Vec::new();
    let mut hashes = Vec::new();
    for call in (0..body.len()).rev() {
        let Some(callee) = hd_tir::inline::known_call(body, call) else {
            continue;
        };
        let supplied = env.supplied_traversal(body.item, &callee);
        let (def, targs) = if let Some((copy, _, args, _)) = &supplied {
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
        let kind = supplied.as_ref().map(|s| s.3);
        let walk = kind == Some(Traversal::Walk) || env.generated_structure_walk(def);
        let build = kind == Some(Traversal::Build) || env.generated_structure_build(def);
        let describe = kind == Some(Traversal::Describe) || env.generated_structure_describe(def);
        if (!walk && !build && !describe) || !closed(env, targs) {
            continue;
        }
        let instance = match supplied {
            Some((copy, hash, _, _)) => instantiate(env, copy, hash, def, targs),
            None => instance(env, def, targs, usize::MAX).map(|(copy, hash, _)| (copy, hash)),
        };
        let Some((mut copy, copy_hash)) = instance else {
            continue;
        };
        let mut ordered = None;
        let mut sequential = false;
        if kind == Some(Traversal::Build) {
            if let Some((compact, h, direct)) = counted_build(env, &copy, targs, body, call) {
                ordered = Some(h);
                sequential = direct;
                copy = compact;
            } else if crate::inline::bounded_inline_metadata(&copy).is_none() {
                continue;
            }
        }
        // A data walk first reaches Walker's default `data_*` bridge. Inline
        // those exact hooks before selecting the required `variant` and
        // `member` methods they call. Two bounded passes avoid turning recursive user methods
        // into an inlining fixpoint.
        let mut nested_hashes = if walk {
            let mut hashes = inline_data_walker_methods(env, &mut copy, Phase::Caller);
            hashes.extend(inline_walker_methods(env, &mut copy, Phase::Caller));
            hashes.extend(inline_always_methods(env, &mut copy, Phase::Caller));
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
            let phase = if ordered.is_some() {
                Phase::Counted
            } else {
                Phase::Caller
            };
            let mut hashes = inline_source_methods(env, &mut copy, phase);
            // `Source.data_variant` and `data_member` default to the ordinary
            // hooks. A second bounded pass copies those selected concrete
            // hooks without opening recursive user code.
            hashes.extend(inline_source_methods(env, &mut copy, phase));
            hashes
        };
        nested_hashes.extend(ordered);
        nested_hashes.extend(inline_selected_methods_with(
            env,
            &mut copy,
            if sequential && allow_nested {
                Phase::Nested
            } else {
                Phase::Hook
            },
            &|_| true,
        ));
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
            places: 0,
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

fn inline_source_methods(env: &dyn FactEnv, body: &mut Body, phase: Phase) -> Vec<Hash128> {
    let source = env.source_trait();
    inline_selected_methods_with(
        env,
        body,
        phase,
        &|callee| matches!(callee, Callee::TraitMethod { trait_, .. } if *trait_ == source),
    )
}

/// Cost: one row visit and one check per constructor operand. A known
/// variant uses the active payload alone, as in rustc drop elaboration.
/// Also deletes the generated handle records whose accessors all folded
/// ([`unused::drop_unused`]), when building them has no observable effects
/// ([`StructureEnv::inert_handle`]); returns the hashes of the handle
/// bodies that decided it. Each factory is asked once: linear in the
/// body and in the distinct factories it calls.
fn drop_unused_records(env: &dyn StructureEnv, body: &mut Body) -> Vec<Hash128> {
    let mut asked = hd_base::HashMap::<(DefId, TyList), bool>::default();
    let mut hashes = Vec::new();
    let mut inert = vec![false; body.len()];
    for (i, inert) in inert.iter_mut().enumerate() {
        if body.tags[i] == Tag::NewVariant {
            *inert = env.inert_variant(body, i);
            continue;
        }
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
    if inert.contains(&true) {
        crate::unused::drop_unused(body, &|_, i| inert.get(i) == Some(&true));
    }
    hashes
}

/// Copies the selected concrete walker methods into one specialized walk.
/// These methods take `&mut self`, which deliberately keeps them out of the
/// general inliner; here the generated traversal and closed receiver prove
/// the narrower copy safe.
fn inline_walker_methods(env: &dyn FactEnv, body: &mut Body, phase: Phase) -> Vec<Hash128> {
    inline_selected_methods_with(
        env,
        body,
        phase,
        &|callee| matches!(callee, Callee::TraitMethod { trait_, .. } if *trait_ == env.walker_trait()),
    )
}

fn inline_data_walker_methods(env: &dyn FactEnv, body: &mut Body, phase: Phase) -> Vec<Hash128> {
    let variant = env.walker_data_variant();
    let member = env.walker_data_member();
    inline_selected_methods_with(
        env,
        body,
        phase,
        &|callee| matches!(callee, Callee::TraitMethod { method, .. } if *method == variant || *method == member),
    )
}

fn inline_always_methods(env: &dyn FactEnv, body: &mut Body, phase: Phase) -> Vec<Hash128> {
    inline_selected_methods_with(
        env,
        body,
        phase,
        &|callee| matches!(callee, Callee::TraitMethod { method, .. } if env.inline_hint(*method) == InlineHint::Always),
    )
}

fn inline_selected_methods(
    env: &dyn FactEnv,
    body: &mut Body,
    selected: &dyn Fn(&Callee) -> bool,
) -> Vec<Hash128> {
    inline_selected_methods_with(env, body, Phase::Caller, selected)
}

#[derive(Clone, Copy)]
enum Phase {
    Caller,
    Shared,
    /// Price both source bridge layers by emitted site, including
    /// repeated fields of the same type. Each layer has one budget.
    Counted,
    /// One selection after the generated bridges. Each hook copy
    /// is charged separately, with no retry on the newly exposed calls.
    Hook,
    /// The same hook budget with one level of concrete derivation.
    Nested,
}

/// Leave nested derivations to their own specialization. A method
/// inspecting facts needs mono's argument-context fold. Copying it
/// early loses the known fact source at that boundary.
fn inspects_facts(env: &dyn FactEnv, body: &Body) -> bool {
    (0..body.len()).any(|i| {
        matches!(hd_tir::inline::plain_call(body, i), Some(Callee::Item { def, .. }) if env.reads_fact(def))
    })
}

fn inline_selected_methods_with(
    env: &dyn FactEnv,
    body: &mut Body,
    phase: Phase,
    selected: &dyn Fn(&Callee) -> bool,
) -> Vec<Hash128> {
    let mut sites = Vec::new();
    let mut hashes = Vec::new();
    // Cost: at most four fixed phases, each expanding by at most
    // COPY_METADATA_BUDGET per input call. Shared traversals are built
    // once. The last phase budgets only the additional hook bodies.
    let mut remaining = match phase {
        Phase::Counted | Phase::Hook | Phase::Nested => crate::inline::COPY_METADATA_BUDGET,
        Phase::Shared => usize::MAX,
        Phase::Caller => {
            let Some(remaining) = crate::inline::bounded_inline_metadata(body)
                .and_then(|used| crate::inline::COPY_METADATA_BUDGET.checked_sub(used))
            else {
                return hashes;
            };
            remaining
        }
    };
    // cost: one preparation per (method, type arguments, phase). Each
    // selected call writes one copy of that template into the output.
    // Caller bridge phases price each implementation once. Repeated fields
    // with the same type share resolution and instantiation, but not places:
    // fits_call adjusts the local types of each emitted site independently.
    let mut prepared = hd_base::HashMap::default();
    for call in (0..body.len()).rev() {
        let Some(callee @ Callee::TraitMethod { .. }) = hd_tir::inline::known_call(body, call)
        else {
            continue;
        };
        if !selected(&callee) {
            continue;
        }
        let Some((def, args)) = env.impl_target(&callee).or_else(|| {
            if matches!(phase, Phase::Nested) {
                env.private_template(&callee)
            } else {
                None
            }
        }) else {
            continue;
        };
        let Some((template, hash, cost)) = prepared.entry((def, args)).or_insert_with(|| {
            if matches!(phase, Phase::Hook | Phase::Nested)
                && ((matches!(phase, Phase::Hook) && env.derived_method(def))
                    || env.inline_hint(def) == InlineHint::Never
                    || !closed(env, args))
            {
                return None;
            }
            let (mut copy, hash, left) = instance(env, def, args, remaining)?;
            if matches!(phase, Phase::Nested) && env.derived_method(def) {
                let next = specialize(env, &mut copy, hash, false);
                if next == hash || copy.tags.contains(&Tag::Loop) {
                    return None;
                }
                let next = env.simplify(&mut copy, true, next)?;
                let price = crate::inline::bounded_inline_metadata(&copy)?;
                copy.kind = BodyKind::Fn;
                return Some((copy, next, price));
            }
            if matches!(phase, Phase::Hook | Phase::Nested)
                && (copy.kind != BodyKind::Fn
                    // Keep loops out of the caller's inline budget so the
                    // generated field lookup can still fold away (#3103).
                    || copy.tags.contains(&Tag::Loop)
                    || inspects_facts(env, &copy))
            {
                return None;
            }
            let cost = remaining - left;
            if matches!(phase, Phase::Caller) {
                remaining = left;
            }
            copy.kind = BodyKind::Fn;
            Some((copy, hash, cost))
        }) else {
            continue;
        };
        if matches!(phase, Phase::Counted | Phase::Hook | Phase::Nested) && *cost > remaining {
            // A partially unrolled walk keeps the shared method and
            // its copies. Keep the shared calls when repetitions overflow.
            return Vec::new();
        }
        let mut copy = template.clone();
        let hash = *hash;
        if !fits_call(env, body, call, &mut copy) {
            continue;
        }
        if matches!(phase, Phase::Counted | Phase::Hook | Phase::Nested) {
            remaining -= *cost;
        }
        sites.push(Site {
            call,
            copy,
            by_value: 0,
            by_ref: 0,
            places: 0,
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

// Every arm of a generated build calls the same Source[S].next.
// Cost: find its first call once per build. The closed next body and
// the regenerated traversal independently have to fit the copy budget.
fn source_cursor(env: &dyn FactEnv, b: &Body) -> Option<(u32, Hash128)> {
    let callee = (0..b.len())
        .filter_map(|i| hd_tir::inline::known_call(b, i))
        .find(|callee| {
            matches!(callee, Callee::TraitMethod { trait_, method, .. }
                if *trait_ == env.source_trait() && env.source_method(*method,"next"))
        })?;
    let (def, targs) = env.impl_target(&callee)?;
    let (next, hash, _) = instance(env, def, targs, crate::inline::COPY_METADATA_BUDGET)?;
    Some((ordered::cursor(env, &next)?, hash))
}

fn counted_build(
    env: &dyn FactEnv,
    b: &Body,
    args: TyList,
    caller: &Body,
    call: usize,
) -> Option<(Body, Hash128, bool)> {
    let (cursor, hash) = source_cursor(env, b)?;
    let mut key = StableHasher::new("ordered-source-v2");
    key.hash(hash);
    if ordered::starts_at_zero(caller, call, cursor)
        && let Some((subject, hooks)) =
            ordered::sequence(env, b, *env.pool().list_items(args).first()?)
        && let Some(compact) = env.counted_build(b.item, args, cursor, true, subject)
        && crate::inline::bounded_inline_metadata(&compact).is_some()
    {
        key.hash(hooks);
        return instantiate(env, compact, key.finish(), b.item, args)
            .map(|(copy, h)| (copy, h, true));
    }
    let compact = env.counted_build(b.item, args, cursor, false, None)?;
    crate::inline::bounded_inline_metadata(&compact)?;
    instantiate(env, compact, hash, b.item, args).map(|(copy, h)| (copy, h, false))
}
