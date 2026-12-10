//! Conditional generated-handle effects over the ordinary semantic call graph.
//! No body copy, ownership layout, or separate context engine is needed.

use super::{
    Body, CallMemory, Callee, ChoiceKind, DefId, Env, HashMap, InlineEnv, Node, OwnCx, Pass,
    ProgramEnv, RefCell, StructureEnv, Tri, Ty, TyData, TyList, lock,
};
use hd_tir::ir::Ref;
use hd_tir::own::EffectIndex;
use hd_tir::own::memory_effects::{BodyEffects, HandleOrigin, Transfer, ValueSource, Writes};
use std::sync::Arc;

struct View<'a, 'e> {
    env: &'a Env<'e>,
    instance: Option<Node>,
    types: RefCell<HashMap<Ty, Ty>>,
    callees: RefCell<HashMap<Callee, Callee>>,
}

impl<'a, 'e> View<'a, 'e> {
    fn new(env: &'a Env<'e>, instance: Option<Node>) -> Self {
        Self {
            env,
            instance,
            types: RefCell::default(),
            callees: RefCell::default(),
        }
    }
    fn ty(&self, ty: Ty) -> Ty {
        let Some((def, args)) = self.instance else {
            return ty;
        };
        if !self.env.is_open(ty) {
            return ty;
        }
        if let Some(&value) = self.types.borrow().get(&ty) {
            return value;
        }
        let value = hd_mono::subst(&self.env.run.pool, self.env, def, args, ty);
        self.types.borrow_mut().insert(ty, value);
        value
    }
    fn list(&self, args: TyList) -> TyList {
        let pool = &self.env.run.pool;
        pool.list(
            &pool
                .list_items(args)
                .iter()
                .map(|&ty| self.ty(ty))
                .collect::<Vec<_>>(),
        )
    }
    fn callee(&self, callee: &Callee) -> Callee {
        if self.instance.is_none() {
            return callee.clone();
        }
        if let Some(value) = self.callees.borrow().get(callee) {
            return value.clone();
        }
        let value = match *callee {
            Callee::Item { def, targs } => Callee::Item {
                def,
                targs: self.list(targs),
            },
            Callee::TraitMethod {
                trait_,
                method,
                self_ty,
                targs,
                choice,
            } => {
                let self_ty = self.ty(self_ty);
                let targs = self.list(targs);
                let choice = if choice.0 == ChoiceKind::Bound {
                    InlineEnv::select_impl(self.env, trait_, self_ty, targs)
                        .map_or(choice, |def| (ChoiceKind::Impl, def.raw()))
                } else {
                    choice
                };
                Callee::TraitMethod {
                    trait_,
                    method,
                    self_ty,
                    targs,
                    choice,
                }
            }
        };
        self.callees
            .borrow_mut()
            .insert(callee.clone(), value.clone());
        value
    }
}

// Only the structural effect index reads this view. The ownership passes
// continue to use Env and their existing physical-layout admission.
impl OwnCx for View<'_, '_> {
    fn declares_binding(&self, init: hd_base::DefId, global: hd_base::DefId) -> bool {
        OwnCx::declares_binding(self.env, init, global)
    }
    fn temporary_owner_name(&self) -> hd_base::Symbol {
        OwnCx::temporary_owner_name(self.env)
    }
    fn counted(&self, ty: Ty) -> bool {
        OwnCx::counted(self.env, self.ty(ty))
    }
    fn holds_drop(&self, ty: Ty) -> Tri {
        OwnCx::holds_drop(self.env, self.ty(ty))
    }
    fn own_drop(&self, ty: Ty) -> Tri {
        OwnCx::own_drop(self.env, self.ty(ty))
    }
    fn holds_ref(&self, ty: Ty) -> bool {
        OwnCx::holds_ref(self.env, self.ty(ty))
    }
    fn holds_local_ref(&self, ty: Ty) -> bool {
        OwnCx::holds_local_ref(self.env, self.ty(ty))
    }
    fn holds_suspension(&self, ty: Ty) -> bool {
        OwnCx::holds_suspension(self.env, self.ty(ty))
    }
    fn counted_refs_only(&self, ty: Ty) -> bool {
        OwnCx::counted_refs_only(self.env, self.ty(ty))
    }
    fn pass(&self, callee: &Callee, k: usize, n: usize) -> Pass {
        // Raw allocation freshness reads the intrinsic's existing ownership
        // contract, without consulting or recording an ownership summary.
        let callee = self.callee(callee);
        let def = match callee {
            Callee::Item { def, .. } => def,
            Callee::TraitMethod { method, .. } => method,
        };
        if self.env.intrinsic(def).is_some() {
            self.env.declared_pass(def, k, n)
        } else {
            Pass::Owned
        }
    }
    fn pass_value(&self, _: Ty, _: usize, _: usize) -> Pass {
        Pass::Owned
    }
    fn received(&self, _: DefId, _: usize, _: usize) -> Pass {
        Pass::Owned
    }
    fn may_write(&self, _: &Callee) -> bool {
        true
    }
    fn parts(&self, _: Ty, _: Option<u32>, _: &mut Vec<Ty>) -> bool {
        false
    }
    fn holds_coll(&self, _: Ty) -> bool {
        false
    }
    fn room_pointer(&self, b: &Body, word: u32) -> bool {
        OwnCx::room_pointer(self.env, b, word)
    }
    fn keeps_unique(&self, callee: &Callee) -> bool {
        OwnCx::keeps_unique(self.env, &self.callee(callee))
    }
    fn call_memory(&self, callee: &Callee) -> CallMemory {
        OwnCx::call_memory(self.env, &self.callee(callee))
    }
}

fn requirement(origin: HandleOrigin) -> Writes {
    match origin {
        HandleOrigin::Trusted => Writes::default(),
        HandleOrigin::Parameter(index) => Writes::handle(index),
        HandleOrigin::Unknown => Writes::EXTERNAL,
    }
}

/// Whether `def`'s body only makes one call, through a function value it
/// reads from a field of the record its first parameter refers to, a
/// field the generator fills with a quiet closure
/// (`hd_structure::quiet_handle_field`), and otherwise writes only its
/// own locals: a handle record's accessor, `(self.f)(x)`. Given a
/// generated handle, a call of it writes nothing. One pass over the body.
fn quiet_forwarder(env: &Env<'_>, def: DefId) -> bool {
    use hd_tir::ir::{Proj, Root, place};
    let Some((body, _)) = InlineEnv::checked_body(env, def) else {
        return false;
    };
    let Some(&first) = hd_tir::own::params(body).first() else {
        return false;
    };
    let mut call = None;
    for (i, &tag) in body.tags.iter().enumerate() {
        let local_store = tag == hd_tir::Tag::Store && body.data[i][0] & place::BARE_LOCAL != 0;
        if tag == hd_tir::Tag::CallValue && call.is_none() {
            call = Some(i);
        } else if !local_store
            && matches!(
                tag,
                hd_tir::Tag::Call
                    | hd_tir::Tag::CallValue
                    | hd_tir::Tag::DefaultCall
                    | hd_tir::Tag::Intrinsic
                    | hd_tir::Tag::Await
                    | hd_tir::Tag::AwaitValue
                    | hd_tir::Tag::AwaitAll
                    | hd_tir::Tag::Store
            )
        {
            return false;
        }
    }
    let Some(callee) = call.and_then(|c| Ref(body.data[c][0]).as_inst()) else {
        return false;
    };
    let callee = callee.0 as usize;
    if body.tags[callee] != hd_tir::Tag::Read {
        return false;
    }
    let view = body.view(body.data[callee][0]);
    let mut steps = view.steps(body);
    let (Root::Local(l), Some(Proj::Deref), Some(Proj::Field(k)), None) =
        (view.root, steps.next(), steps.next(), steps.next())
    else {
        return false;
    };
    let pool = &env.run.pool;
    let TyData::Ref { inner, .. } = pool.get(body.local_ty[first as usize]) else {
        return false;
    };
    let TyData::Adt(hd_types::AdtId::Declared(record), _) = pool.get(inner) else {
        return false;
    };
    let names = env.run.names();
    let Some(hd_resolve::ItemData::Struct(fields, _)) = env.p.items.get(record).map(|i| &i.data)
    else {
        return false;
    };
    l == first
        && fields
            .get(k as usize)
            .is_some_and(|f| hd_structure::quiet_handle_field(&names, record, names.text(f.name)))
}

fn value(facts: &[HandleOrigin], word: u32) -> HandleOrigin {
    Ref(word)
        .as_inst()
        .and_then(|v| facts.get(v.0 as usize))
        .copied()
        .unwrap_or_default()
}

fn equation(
    env: &Env<'_>,
    body: &Body,
    index: &EffectIndex,
    instance: Option<Node>,
) -> BodyEffects {
    let view = View::new(env, instance);
    // These summaries describe synchronous calls; awaits remain opaque even
    // though the inliner can now discover their statically known callees.
    let mut handles = vec![HandleOrigin::Unknown; body.len()];
    for (i, source) in index.value_sources(body).iter().enumerate() {
        handles[i] = match *source {
            ValueSource::Parameter(parameter) => HandleOrigin::Parameter(parameter),
            ValueSource::Value(word) => value(&handles, word),
            ValueSource::Producer => (body.tags[i] != hd_tir::Tag::Await)
                .then(|| hd_tir::inline::known_call(body, i))
                .flatten()
                .map(|callee| view.callee(&callee))
                .and_then(|callee| env.callee_node(&callee))
                .and_then(|node| StructureEnv::generated_structure_handle(env, node.0))
                .map_or(HandleOrigin::Unknown, |_| HandleOrigin::Trusted),
        };
    }
    // A call of a handle record's accessor writes nothing when its handle
    // is a generated one; one forwarded from a parameter makes the
    // caller's own write conditional on its argument (`Writes::handle`).
    let mut quiet = vec![false; body.len()];
    let mut required = Writes::default();
    let mut forwarders = HashMap::<DefId, bool>::default();
    for i in 0..body.len() {
        if body.tags[i] == hd_tir::Tag::Await {
            continue;
        }
        let Some(callee) = hd_tir::inline::known_call(body, i) else {
            continue;
        };
        let Some(node) = env.callee_node(&view.callee(&callee)) else {
            continue;
        };
        let Some(&handle) = hd_tir::inline::arguments(body, i).first() else {
            continue;
        };
        let origin = value(&handles, handle);
        if origin == HandleOrigin::Unknown
            || !*forwarders
                .entry(node.0)
                .or_insert_with(|| quiet_forwarder(env, node.0))
        {
            continue;
        }
        quiet[i] = true;
        required.join(requirement(origin));
    }
    let mut out = hd_tir::own::WriteEffects::indexed(body, index).equation_in(&view, &[], &quiet);
    out.direct.join(required);
    for call in &mut out.calls {
        call.callee = view.callee(&call.callee);
        if let Transfer::Arguments(references) = &mut call.transfer {
            let args = hd_tir::inline::arguments(body, call.instruction as usize);
            let origins = args
                .iter()
                .take(64)
                .map(|&word| value(&handles, word))
                .collect();
            call.transfer = Transfer::WithHandles {
                references: std::mem::take(references),
                handles: origins,
            };
        }
    }
    out
}

pub(super) fn writes_after_ownership(env: &Env<'_>, body: &Body, node: Node) -> bool {
    let index = EffectIndex::new(body);
    equation(env, body, &index, Some(node))
        .evaluate(|callee| env.call_writes(callee))
        .any()
}

impl Env<'_> {
    pub(super) fn borrowed_effect<T>(
        &self,
        node: Node,
        f: impl FnOnce(&Body, &EffectIndex) -> T,
    ) -> Option<T> {
        let all = self.run.summaries.as_ref()?;
        {
            let mut depths = lock(&all.effect_depths);
            if self.run.pool.list_items(node.1).iter().any(|&ty| {
                hd_mono::type_argument_depth(&self.run.pool, &mut depths, ty)
                    > u32::from(hd_mono::layout::MAX_DEPTH)
            }) {
                // Emission rejects these same type arguments before requesting
                // a body. This does not exclude an accepted wide instance.
                return None;
            }
        }
        let supplied = self.supplied_walk_family(node);
        let (body, key) = if let Some(family) = &supplied {
            (
                &family.bodies[0],
                (node.0, *self.run.pool.list_items(node.1).first()?),
            )
        } else {
            let (body, _) = self
                .run
                .lazy_body(self.p, node.0)
                .and_then(|b| self.run.decode(b))?;
            (body, (node.0, Ty::POISON))
        };
        let index = lock(&all.effect_indices)
            .entry(key)
            .or_insert_with(|| Arc::new(EffectIndex::new(body)))
            .clone();
        Some(f(body, &index))
    }

    pub(super) fn borrowed_effect_callees(&self, node: Node) -> Vec<Node> {
        self.borrowed_effect(node, |body, _| {
            let view = View::new(self, Some(node));
            let mut seen = hd_base::HashSet::default();
            (0..body.len())
                .filter(|&i| body.tags[i] != hd_tir::Tag::Await)
                .filter_map(|i| hd_tir::inline::known_call(body, i))
                .filter_map(|callee| self.callee_node(&view.callee(&callee)))
                .filter(|node| {
                    self.intrinsic(node.0).is_none()
                        && (self.run.lazy_body(self.p, node.0).is_some()
                            || self.supplied_walk_family(*node).is_some())
                        && !self
                            .run
                            .pool
                            .list_items(node.1)
                            .iter()
                            .any(|&ty| self.is_open(ty))
                        && seen.insert(*node)
                })
                .collect()
        })
        .unwrap_or_default()
    }

    pub(super) fn borrowed_equation(&self, node: Node) -> Option<BodyEffects> {
        self.borrowed_effect(node, |body, index| {
            hd_layout::cached_for_run(self.run.layout_key, || {
                equation(self, body, index, Some(node))
            })
        })
    }

    pub(super) fn conditional_equation(&self, body: &Body) -> BodyEffects {
        hd_layout::cached_for_run(self.run.layout_key, || {
            equation(self, body, &EffectIndex::new(body), None)
        })
    }
}
