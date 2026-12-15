//! Conditional generated-handle effects over the ordinary semantic call graph.
//! No body copy, ownership layout, or separate context engine is needed.

use super::{
    Body, CallMemory, Callee, ChoiceKind, DefId, Env, HashMap, InlineEnv, Node, OwnCx, Pass,
    ProgramEnv, RefCell, StructureEnv, Tri, Ty, TyData, TyList, lock,
};
use hd_base::{Hash128, SliceSort as _};
use hd_tir::ir::Ref;
use hd_tir::own::EffectIndex;
use hd_tir::own::full_copy::sink::{self, Action};
use hd_tir::own::full_copy::{Append, Target};
use hd_tir::own::memory_effects::{BodyEffects, HandleOrigin, Transfer, ValueSource, Writes};
use std::sync::Arc;

mod removal;
pub(super) use removal::Removal;

#[derive(Clone, Copy)]
pub(super) struct Resolved {
    writes: Writes,
    pub(super) appends: u64,
    pub(super) action: Action,
    digest: Hash128,
    discardable: Removal,
}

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
        let supplied = self.supplied_walk_family(node).map(|family| (family, 0));
        let checked = supplied
            .is_none()
            .then(|| self.run.lazy_body(self.p, node.0))
            .flatten();
        // A generated factory of a supplied family has no checked body:
        // its equation comes from the family's body for it, at the
        // family's target type, like the walk's (#3119).
        let supplied = supplied.or_else(|| {
            checked
                .is_none()
                .then(|| self.generated_handle(node))
                .flatten()
        });
        let (body, key) = if let Some((family, at)) = &supplied {
            (
                &family.bodies[*at],
                (node.0, *self.run.pool.list_items(node.1).first()?),
            )
        } else {
            let (body, _) = checked.and_then(|b| self.run.decode(b))?;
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
                            || self.supplied_walk_family(*node).is_some()
                            || self.generated_handle(*node).is_some())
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

    /// What a call of instance `node` may write, as the inliner reads it,
    /// with a digest of that answer and of every answer below it: the
    /// least fixed point of the checked bodies' write equations
    /// ([`Env::borrowed_equation`]) over the strongly connected
    /// components of the calls they make, each solved once its callees'
    /// are. `None` in dev, and for an instance with no equation. #3037.
    ///
    /// A pure function of the program, as a query of rustc's is: the walk's
    /// `memory` table holds a callee's summary only once the walk reaches
    /// it, which depends on the threads' timing, so the inliner, which
    /// runs on entry to a body, never reads it. The table here holds only
    /// whole components, each added in one step after every component it
    /// calls. A walk that meets a member another thread added uses that
    /// member's final answer, and the least fixed point of the rest is
    /// the same. The first answer added is kept, so concurrent walks agree.
    ///
    /// The digest goes into each inlined body's store key
    /// ([`Run::inline_key`]): an answer below a body changes only with it.
    ///
    /// Cost: once per run, each reached instance's equation is made once
    /// and each of its calls visited once (Tarjan's walk, kept on the
    /// heap), then its component solved (`memory_effects::solve`, linear
    /// in the calls) and its digest sorted.
    pub(super) fn resolved_effects(&self, node: Node) -> Option<(Writes, Hash128)> {
        self.resolved_summary(node).map(|r| (r.writes, r.digest))
    }

    pub(super) fn resolved_summary(&self, node: Node) -> Option<Resolved> {
        let all = self.run.summaries.as_ref()?;
        if let Some(&done) = lock(&all.resolved).get(&node) {
            return Some(done);
        }
        let mut walk = Resolution::default();
        walk.enter(self, node)?;
        while let Some(top) = walk.frames.last() {
            crate::work::effect_step();
            let (node, next) = (top.node, top.next);
            let call = (walk.equations.get(&node))
                .and_then(|effects| effects.calls.get(next))
                .map(|call| self.resolvable(&call.callee));
            if let Some(target) = call {
                if let Some(top) = walk.frames.last_mut() {
                    top.next += 1;
                }
                let Some(target) = target else {
                    continue;
                };
                if let Some(&(index, on_stack)) = walk.seen.get(&target) {
                    if on_stack && let Some(top) = walk.frames.last_mut() {
                        top.low = top.low.min(index);
                    }
                } else if !lock(&all.resolved).contains_key(&target) {
                    walk.enter(self, target);
                }
                continue;
            }
            let Some(done) = walk.frames.pop() else {
                break;
            };
            if done.low == done.index
                && let Some(at) = walk.stack.iter().rposition(|&n| n == done.node)
            {
                let members: Vec<_> = (walk.stack.drain(at..))
                    .filter_map(|member| {
                        if let Some(entry) = walk.seen.get_mut(&member) {
                            entry.1 = false;
                        }
                        Some((member, walk.equations.remove(&member)?))
                    })
                    .collect();
                self.solve_component(all, members);
            }
            if let Some(parent) = walk.frames.last_mut() {
                parent.low = parent.low.min(done.low);
            }
        }
        lock(&all.resolved).get(&node).copied()
    }

    fn leaf_action(&self, callee: &Callee) -> Action {
        let Callee::Item { def, targs } = *callee else {
            return Action::Other;
        };
        let byte = || self.run.pool.list_items(targs) == [Ty::prim(hd_types::Prim::U8)];
        match self.intrinsic(def).as_deref() {
            Some("bytes_len") => Action::Length,
            Some("mem_string_bytes") => Action::Base,
            Some("mem_copy") => Action::Copy,
            Some("ptr_offset") if byte() => Action::Offset,
            Some("ptr_size_of") if byte() => Action::Size { bytes: 1 },
            Some("ptr_align_of") if byte() => Action::Align { bytes: 1 },
            Some("panic") => Action::Panic,
            None if self.declared_call_memory(callee) == CallMemory::Allocate => Action::Allocate,
            _ => Action::Other,
        }
    }

    /// The instance a call of `callee` runs, where its effects come from
    /// a body: not a suspending function's, whose call writes anything,
    /// nor an intrinsic's, which its declaration answers.
    pub(super) fn resolvable(&self, callee: &hd_tir::ir::Callee) -> Option<Node> {
        let node = self.callee_node(callee)?;
        (self.intrinsic(node.0).is_none() && !ProgramEnv::suspends(self, node.0)).then_some(node)
    }

    /// Solves strongly connected component `members` of
    /// [`Env::resolved_effects`]'s walk, with their equations, and adds
    /// its answers and digest to the table in one step.
    fn solve_component(&self, all: &super::Summaries, mut members: Vec<(Node, BodyEffects)>) {
        use hd_tir::own::memory_effects::{Call, Equation};
        // Path order makes the digest the component's own, whichever
        // member the walk entered first.
        members.sort_stable_by_cached_key(|(n, _)| self.run.stable_id(*n).0);
        let index: HashMap<Node, usize> = (members.iter().enumerate())
            .map(|(i, (n, _))| (*n, i))
            .collect();
        // Use exactly the edges of this walk. Consulting a summary for
        // any other call could depend on which unit finished first.
        let mut actions = Vec::with_capacity(members.len());
        let mut appends = Vec::with_capacity(members.len());
        for (node, effects) in &members {
            let fact = self.borrowed_effect(*node, |body, _| {
                let view = View::new(self, Some(*node));
                let calls: HashMap<_, _> = effects
                    .calls
                    .iter()
                    .map(|c| (c.instruction as usize, &c.callee))
                    .collect();
                let params = hd_tir::own::params(body);
                let param = |i: usize| params.get(i).map(|&l| view.ty(body.local_ty[l as usize]));
                let mutable = |ty| {
                    matches!(
                        self.run.pool.get(ty),
                        TyData::Ref {
                            mutable: true,
                            counted: false,
                            ..
                        }
                    )
                };
                let buffer = |ty| {
                    let ty = match self.run.pool.get(ty) {
                        TyData::Ref { inner, .. } => inner,
                        _ => ty,
                    };
                    self.run.pool.sole_arg(ty, self.run.known.buffer)
                        == Some(Ty::prim(hd_types::Prim::U8))
                };
                let size = Ty::prim(hd_types::Prim::Usize);
                // Only inspect possible terminal signatures. A by-value copy
                // of the receiver never establishes a mutation of the caller.
                let candidate = match (params.len(), param(0), param(1)) {
                    (1, Some(first), None) => first == size || buffer(first),
                    (3, Some(first), Some(second)) => {
                        first == size && second == size && param(2) == Some(size)
                    }
                    (2, Some(first), Some(second)) if second == size => {
                        first == size || mutable(first) || buffer(first)
                    }
                    (2, Some(first), Some(Ty::STRING)) => mutable(first),
                    _ => false,
                };
                let action = if candidate {
                    sink::classify(
                        body,
                        |i| {
                            if let Some(c) = body.callee(i) {
                                let leaf = self.leaf_action(&view.callee(&c));
                                if leaf != Action::Other {
                                    return leaf;
                                }
                            }
                            if let Some(n) = calls.get(&i).and_then(|c| self.resolvable(c)) {
                                if !index.contains_key(&n) {
                                    return lock(&all.resolved)
                                        .get(&n)
                                        .map_or(Action::Other, |r| r.action);
                                }
                                return Action::Other;
                            }
                            Action::Other
                        },
                        |ty| buffer(view.ty(ty)),
                    )
                } else {
                    Action::Other
                };
                if action == Action::Append
                    && (param(1) != Some(Ty::STRING) || !param(0).is_some_and(mutable))
                {
                    return (Action::Other, Append::new(0));
                }
                if action == Action::Append {
                    return (action, Append::new(1));
                }
                (
                    action,
                    Append::infer(
                        body,
                        |ty| {
                            matches!(
                                self.run.pool.get(view.ty(ty)),
                                TyData::Ref {
                                    mutable: true,
                                    counted: false,
                                    ..
                                }
                            )
                        },
                        |i| {
                            let Some(n) = calls.get(&i).and_then(|c| self.resolvable(c)) else {
                                return Target::Known(0);
                            };
                            if let Some(&k) = index.get(&n) {
                                Target::Member(k)
                            } else {
                                Target::Known(lock(&all.resolved).get(&n).map_or(0, |r| r.appends))
                            }
                        },
                    ),
                )
            });
            let (action, append) = fact.unwrap_or_else(|| (Action::Other, Append::new(0)));
            actions.push(action);
            appends.push(append);
        }
        let appends = Append::component(appends);
        let mut below = Vec::new();
        let mut equations = Vec::with_capacity(members.len());
        for (_, effects) in &mut members {
            let mut equation = Equation {
                direct: effects.direct,
                calls: Vec::new(),
            };
            for call in std::mem::take(&mut effects.calls) {
                crate::work::effect_step();
                let target = self.callee_node(&call.callee);
                if target.is_some_and(|n| ProgramEnv::suspends(self, n.0)) {
                    equation.direct.join(call.transfer.apply(Writes::EXTERNAL));
                } else if let Some(&callee) = target.and_then(|n| index.get(&n)) {
                    equation.calls.push(Call {
                        callee,
                        transfer: call.transfer,
                    });
                } else if let Some(&Resolved { writes, digest, .. }) = (self
                    .resolvable(&call.callee))
                .and_then(|n| lock(&all.resolved).get(&n).copied())
                .as_ref()
                {
                    below.push(digest.0);
                    equation.direct.join(call.transfer.apply(writes));
                } else {
                    equation
                        .direct
                        .join(call.transfer.apply(self.declared_writes(&call.callee)));
                }
            }
            equations.push(equation);
        }
        let solved = hd_tir::own::memory_effects::solve(&equations);
        // A cycle cannot prove termination. Even a singleton may
        // have a self-edge. Only edges inside this component remain
        // in the equations after substituting the solved children.
        let discardable = if members.len() == 1 && equations[0].calls.is_empty() && !solved[0].any()
        {
            self.borrowed_effect(members[0].0, |body, _| {
                self.allocation_only(members[0].0, body, all)
            })
            .unwrap_or(Removal::Never)
        } else {
            Removal::Never
        };
        let mut digest = hd_base::StableHasher::new("inliner-effects-v4");
        match discardable {
            Removal::Never => digest.u8(0),
            Removal::Always => digest.u8(1),
            Removal::Zero(k) => {
                digest.u8(2);
                digest.len(k);
            }
        }
        digest.len(members.len());
        for ((((node, _), &writes), &mask), &action) in
            members.iter().zip(&solved).zip(&appends).zip(&actions)
        {
            action.write_digest(&mut digest);
            digest.u64(mask);
            digest.hash(self.run.stable_id(*node));
            digest.hash(super::reuse::memory_answer(Some(writes)));
        }
        below.sort_stable();
        below.dedup();
        digest.len(below.len());
        for d in below {
            digest.hash(Hash128(d));
        }
        let digest = digest.finish();
        let mut resolved = lock(&all.resolved);
        for ((((node, _), writes), appends), action) in
            members.iter().zip(solved).zip(appends).zip(actions)
        {
            resolved.entry(*node).or_insert(Resolved {
                writes,
                appends,
                action,
                digest,
                discardable,
            });
        }
    }

    // Implicit cleanup is absent from checked TIR. Even a fresh
    // allocator can run a parameter's destructor on its early exit.
    fn no_local_cleanup(view: &View<'_, '_>, body: &Body) -> bool {
        body.local_ty
            .iter()
            .all(|&ty| view.holds_drop(ty) == Tri::No)
    }

    // LLVM Local.cpp, wouldInstructionBeTriviallyDead: removable
    // allocation is distinct from a readonly call that may still trap
    // or diverge. Propagate that property through ordinary constructors.
    fn allocation_only(&self, node: Node, body: &Body, all: &super::Summaries) -> Removal {
        use hd_tir::ir::{BodyKind, PrimOp, Tag};
        if body.kind != BodyKind::Fn {
            return Removal::Never;
        }
        let view = View::new(self, Some(node));
        if !Self::no_local_cleanup(&view, body) {
            return Removal::Never;
        }
        // A temporary with a destructor must leave in the result, whose
        // final owner here is the immortal handle, never a discarded local.
        let mut returned = vec![false; body.len()];
        let Some(&root) = body.sub_root.first() else {
            return Removal::Never;
        };
        returned[root as usize] = true;
        for i in (0..body.len()).rev() {
            crate::work::effect_step();
            let leaves = returned[i];
            let mut forward = |word| {
                if let Some(at) = Ref(word).as_inst() {
                    returned[at.0 as usize] = true;
                }
            };
            if body.tags[i] == Tag::Return {
                forward(body.data[i][0]);
            } else if leaves {
                let tag = body.tags[i];
                if tag == Tag::Block {
                    forward(body.data[i][1]);
                } else if tag == Tag::Scope {
                    if let Some(value) = body.wrapper_value(i) {
                        forward(value);
                    }
                } else if matches!(tag, Tag::NewStruct | Tag::NewVariant | Tag::NewTuple) {
                    for word in body.value_operands(i).unwrap_or_default() {
                        forward(word);
                    }
                }
            } else if matches!(
                body.tags[i],
                Tag::Call | Tag::NewStruct | Tag::NewVariant | Tag::NewTuple
            ) && view.holds_drop(body.ty[i]) != Tri::No
            {
                return Removal::Never;
            }
        }
        let params = removal::parameters(body);
        let mut required = Removal::Always;
        let safe = body.tags.iter().enumerate().all(|(i, tag)| {
            crate::work::effect_step();
            match tag {
                Tag::Block
                | Tag::Scope
                | Tag::Break
                | Tag::Return
                | Tag::NewStruct
                | Tag::NewVariant
                | Tag::NewTuple
                | Tag::ItemRef => true,
                Tag::Read => body.local_read(i).is_some(),
                Tag::Store => body
                    .stored_local(i)
                    .is_some_and(|(id, whole)| whole && params[id.idx()] == Removal::Never),
                Tag::Prim => matches!(
                    PrimOp::from_u32(body.data[i][0]),
                    Some(
                        PrimOp::BitAnd
                            | PrimOp::BitOr
                            | PrimOp::BitXor
                            | PrimOp::Not
                            | PrimOp::Eq
                            | PrimOp::Ne
                            | PrimOp::Lt
                            | PrimOp::Le
                            | PrimOp::Gt
                            | PrimOp::Ge
                    )
                ),
                Tag::Call => body.callee(i).is_some_and(|callee| {
                    let callee = view.callee(&callee);
                    required = required.both(
                        self.requirement(&callee, all, Some(node))
                            .at(body, i, &params),
                    );
                    required != Removal::Never
                }),
                _ => false,
            }
        });
        if safe { required } else { Removal::Never }
    }

    fn requirement(
        &self,
        callee: &Callee,
        all: &super::Summaries,
        parent: Option<Node>,
    ) -> Removal {
        if matches!(callee,Callee::Item{def,..} if matches!(self.intrinsic(*def).as_deref(),Some("ptr_size_of"|"ptr_align_of"|"ptr_needs_drop")))
        {
            return Removal::Always;
        }
        let Some(child) = self.resolvable(callee) else {
            return Removal::Never;
        };
        if Some(child) == parent {
            return Removal::Never;
        }
        if matches!(self.declared_call_memory(callee), CallMemory::Allocate) {
            // Fresh entries have no outgoing edge in the memory equations.
            // Cache their independent, non-recursive guard analysis once.
            if let Some(&found) = lock(&all.alloc_guards).get(&child) {
                return found;
            }
            let answer = self
                .borrowed_effect(child, |body, _| {
                    if Self::no_local_cleanup(&View::new(self, Some(child)), body) {
                        removal::early_return(body)
                    } else {
                        Removal::Never
                    }
                })
                .unwrap_or(Removal::Never);
            lock(&all.alloc_guards).insert(child, answer);
            return answer;
        }
        if parent.is_none() {
            self.resolved_effects(child);
        }
        lock(&all.resolved)
            .get(&child)
            .map_or(Removal::Never, |r| r.discardable)
    }

    pub(super) fn discardable_call(&self, node: Node, b: &Body, i: usize) -> bool {
        let Some(callee) = b.callee(i) else {
            return false;
        };
        let target = View::new(self, Some(node)).callee(&callee);
        self.discardable_target(&target, b, i)
    }

    pub(super) fn discardable_target(&self, target: &Callee, b: &Body, i: usize) -> bool {
        self.run
            .summaries
            .as_ref()
            .is_some_and(|all| self.requirement(target, all, None).at(b, i, &[]) == Removal::Always)
    }

    pub(super) fn conditional_equation(&self, body: &Body) -> BodyEffects {
        hd_layout::cached_for_run(self.run.layout_key, || {
            equation(self, body, &EffectIndex::new(body), None)
        })
    }
}

/// [`Env::resolved_effects`]'s walk: Tarjan's, kept on the heap.
#[derive(Default)]
struct Resolution {
    /// The instances entered, each by its entry index and whether it is
    /// still on the stack; one with no equation is never on it.
    seen: HashMap<Node, (usize, bool)>,
    /// The entered instances whose component is open.
    stack: Vec<Node>,
    /// Their equations.
    equations: HashMap<Node, BodyEffects>,
    frames: Vec<Frame>,
}

/// An instance the walk is visiting the calls of, up to `next`.
struct Frame {
    node: Node,
    next: usize,
    index: usize,
    low: usize,
}

impl Resolution {
    /// Enters `node`: `None` when it has no equation, which leaves it to
    /// its declaration.
    fn enter(&mut self, env: &Env<'_>, node: Node) -> Option<()> {
        let index = self.seen.len();
        let Some(effects) = env.borrowed_equation(node) else {
            self.seen.insert(node, (index, false));
            return None;
        };
        self.seen.insert(node, (index, true));
        self.stack.push(node);
        self.equations.insert(node, effects);
        self.frames.push(Frame {
            node,
            next: 0,
            index,
            low: index,
        });
        Some(())
    }
}
