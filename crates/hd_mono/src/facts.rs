//! Declaration-fact argument contexts, following LLVM `FunctionSpecialization`'s
//! argument signatures and separate clones. Values and their initializers stay
//! in the ordinary body. Only their immutable, exact-type shape travels here.
//!
//! cost: shapes are hash-consed DAGs: `Pair(x, x)` adds one node, not two expanded
//! trees. Each body is visited in topological order, O(instructions + operand
//! and projection words); mutable or multiply stored roots are unknown.

use hd_base::{Hash128, HashMap, StableHasher};
use hd_tir::ir::{Body, Coercion, LocalStores, NONE, PlaceRoot, Proj, Ref, Tag, ref_word};
use hd_types::{InternPool, Ty, TyData, TyList};

mod collect;
pub(crate) mod useful;

/// The same source proof serves pre-ownership folds and mono contexts.
pub trait SourceEnv {
    fn fact_pool(&self) -> &InternPool;
    fn fact_source(&self, def: hd_base::DefId, args: TyList) -> Option<Body>;
    fn fact_items_type(&self) -> Option<Ty>;
    fn fact_value_type(&self) -> Option<Ty> {
        None
    }
    fn fact_type_hash(&self, ty: Ty) -> Hash128;
}

pub struct Context<'a> {
    pub defaults: &'a [(u32, crate::defaults::Value)],
    pub params: &'a [Origin],
    pub origins: &'a mut Origins,
    pub sources: &'a mut HashMap<(hd_base::DefId, TyList), Origin>,
}

/// Each compiler-owned factory once; cycles contribute unknown. The explicit
/// DFS stack has one frame per reachable factory, independent of native depth.
pub fn prepare_sources(
    origins: &mut Origins,
    sources: &mut HashMap<(hd_base::DefId, TyList), Origin>,
    env: &dyn SourceEnv,
    body: &Body,
) {
    let mut stack: Vec<_> = factory_calls(body)
        .into_iter()
        .map(|key| (key, None))
        .collect();
    let mut visiting = hd_base::HashSet::default();
    while let Some((key, ready)) = stack.pop() {
        if let Some(source) = ready {
            let values = origins.analyze(
                env.fact_pool(),
                (env.fact_items_type(), env.fact_value_type(), true),
                &|ty| env.fact_type_hash(ty),
                &source,
                &[],
                sources,
            );
            let origin = source
                .sub_root
                .first()
                .and_then(|&r| values.get(r as usize))
                .copied()
                .unwrap_or(UNKNOWN);
            sources.insert(key, origin);
            visiting.remove(&key);
            continue;
        }
        if sources.contains_key(&key) {
            continue;
        }
        if !visiting.insert(key) {
            sources.insert(key, UNKNOWN);
            continue;
        }
        let Some(source) = env.fact_source(key.0, key.1) else {
            sources.insert(key, UNKNOWN);
            visiting.remove(&key);
            continue;
        };
        let children = factory_calls(&source);
        stack.push((key, Some(source)));
        stack.extend(children.into_iter().map(|key| (key, None)));
    }
}

#[must_use]
pub fn factory_calls(body: &Body) -> Vec<(hd_base::DefId, TyList)> {
    (0..body.len())
        .filter_map(|i| {
            if body.tags[i] == Tag::DefaultCall {
                let r = body.record(body.data[i][0]);
                return Some((hd_base::DefId::from_raw(*r.first()?), TyList(*r.get(1)?)));
            }
            if !body.tags[i].is_call() {
                return None;
            }
            match body.callee(i)? {
                hd_tir::ir::Callee::Item { def, targs } => Some((def, targs)),
                hd_tir::ir::Callee::TraitMethod { .. } => None,
            }
        })
        .collect()
}

pub type Origin = u32;
pub const UNKNOWN: Origin = 0;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Node {
    Unknown,
    Parts(Vec<Origin>),
    Items(Vec<Origin>),
    Reference(Origin),
    Dynamic(u32),
}

#[derive(Default)]
pub struct Origins {
    nodes: Vec<Node>,
    ids: HashMap<Node, Origin>,
    hashes: Vec<Hash128>,
    types: HashMap<Ty, u32>,
    identities: HashMap<Hash128, u32>,
    type_hashes: Vec<Hash128>,
    has_facts: Vec<bool>,
    slots: HashMap<Origin, Option<HashMap<u32, usize>>>,
    #[cfg(test)]
    work: usize,
}

impl Origins {
    fn intern(&mut self, node: Node, hash: Hash128) -> Origin {
        if self.nodes.is_empty() {
            self.nodes.push(Node::Unknown);
            self.hashes.push(Hash128(0));
            self.has_facts.push(false);
        }
        if let Some(&id) = self.ids.get(&node) {
            return id;
        }
        let id = hd_tir::ir::u32_of(self.nodes.len());
        self.has_facts.push(match &node {
            Node::Items(_) => true,
            Node::Parts(parts) => parts.iter().any(|&p| self.contains_facts(p)),
            Node::Reference(inner) => self.contains_facts(*inner),
            _ => false,
        });
        self.nodes.push(node.clone());
        self.hashes.push(hash);
        self.ids.insert(node, id);
        id
    }

    #[must_use]
    pub fn contains_facts(&self, origin: Origin) -> bool {
        self.has_facts
            .get(origin as usize)
            .copied()
            .unwrap_or(false)
    }

    pub fn parts(&mut self, mut parts: Vec<Origin>) -> Origin {
        #[cfg(test)]
        {
            self.work += parts.len();
        }
        while parts.last() == Some(&UNKNOWN) {
            parts.pop();
        }
        if parts.is_empty() {
            return UNKNOWN;
        }
        let mut h = StableHasher::new("fact-origin-parts-v1");
        h.len(parts.len());
        for &part in &parts {
            h.hash(self.hashes[part as usize]);
        }
        self.intern(Node::Parts(parts), h.finish())
    }

    fn items(&mut self, parts: &[Origin]) -> Origin {
        let mut h = StableHasher::new("fact-origin-items-v1");
        h.len(parts.len());
        for &part in parts {
            h.hash(
                self.hashes
                    .get(part as usize)
                    .copied()
                    .unwrap_or(Hash128(0)),
            );
        }
        let id = self.intern(Node::Items(parts.to_vec()), h.finish());
        if !self.slots.contains_key(&id) {
            let mut slots = HashMap::default();
            let known = parts.iter().enumerate().all(|(slot, &part)| {
                let Some(identity) = self.concrete(part) else {
                    return false;
                };
                slots.entry(identity).or_insert(slot);
                true
            });
            self.slots.insert(id, known.then_some(slots));
        }
        id
    }

    pub fn reference(&mut self, origin: Origin) -> Origin {
        if origin == UNKNOWN {
            return UNKNOWN;
        }
        let mut h = StableHasher::new("fact-origin-reference-v1");
        h.hash(self.hashes[origin as usize]);
        self.intern(Node::Reference(origin), h.finish())
    }

    #[must_use]
    pub fn dereference(&self, origin: Origin) -> Origin {
        match self.nodes.get(origin as usize) {
            Some(Node::Reference(inner)) => *inner,
            _ => UNKNOWN,
        }
    }

    fn dynamic(&mut self, type_hash: &dyn Fn(Ty) -> Hash128, ty: Ty) -> Origin {
        let identity = self.type_identity(type_hash, ty);
        self.intern(Node::Dynamic(identity), self.type_hashes[identity as usize])
    }

    pub fn type_identity(&mut self, fingerprint: &dyn Fn(Ty) -> Hash128, ty: Ty) -> u32 {
        if let Some(&id) = self.types.get(&ty) {
            return id;
        }
        // Reuse mono's canonical type identity: dependency maps are erased,
        // rows/bindings ordered, and closure arguments/captures retained.
        // As instance/cache keys do, this assumes Hash128 collision resistance.
        let hash = fingerprint(ty);
        let id = if let Some(&id) = self.identities.get(&hash) {
            id
        } else {
            let id = hd_tir::ir::u32_of(self.type_hashes.len());
            self.type_hashes.push(hash);
            self.identities.insert(hash, id);
            id
        };
        self.types.insert(ty, id);
        id
    }

    /// The slot of the fact of type identity `want` in the `Facts` that
    /// `origin` is or, for a `find(&self)` receiver, borrows.
    #[must_use]
    pub fn find(&self, origin: Origin, want: u32) -> Option<Option<usize>> {
        let origin = match self.nodes.get(origin as usize) {
            Some(Node::Reference(inner)) => *inner,
            _ => origin,
        };
        self.slots
            .get(&self.field(origin, 0))?
            .as_ref()
            .map(|slots| slots.get(&want).copied())
    }

    #[must_use]
    pub fn items_empty(&self, origin: Origin) -> Option<bool> {
        let origin = match self.nodes.get(origin as usize) {
            Some(Node::Reference(inner)) => *inner,
            _ => origin,
        };
        match self.nodes.get(origin as usize)? {
            Node::Items(items) => Some(items.is_empty()),
            _ => None,
        }
    }

    #[must_use]
    pub fn signature(&self, params: &[Origin]) -> Hash128 {
        let mut h = StableHasher::new("fact-argument-context-v1");
        h.len(params.len());
        for &p in params {
            h.hash(self.hashes.get(p as usize).copied().unwrap_or(Hash128(0)));
        }
        h.finish()
    }

    #[must_use]
    pub fn field(&self, origin: Origin, field: usize) -> Origin {
        match self.nodes.get(origin as usize) {
            Some(Node::Parts(parts) | Node::Items(parts)) => {
                parts.get(field).copied().unwrap_or(UNKNOWN)
            }
            _ => UNKNOWN,
        }
    }

    #[must_use]
    pub fn fields(&self, origin: Origin) -> &[Origin] {
        match self.nodes.get(origin as usize) {
            Some(Node::Parts(parts)) => parts,
            _ => &[],
        }
    }

    #[must_use]
    pub fn concrete(&self, origin: Origin) -> Option<u32> {
        match self.nodes.get(origin as usize)? {
            Node::Dynamic(ty) => Some(*ty),
            _ => None,
        }
    }

    fn project(&self, body: &Body, mut origin: Origin, path: &[Proj]) -> Origin {
        for step in path {
            origin = match step {
                Proj::Field(field) => self.field(origin, *field as usize),
                Proj::Deref => match self.nodes.get(origin as usize) {
                    Some(Node::Reference(inner)) => *inner,
                    _ => UNKNOWN,
                },
                Proj::Elem(index) => (index.0 & Ref::CONST_BIT != 0)
                    .then_some(index.0 & !Ref::CONST_BIT)
                    .and_then(|k| {
                        let (_, bits) = body.consts.get(k as usize)?;
                        Some(self.field(origin, usize::try_from(*bits).ok()?))
                    })
                    .unwrap_or(UNKNOWN),
                Proj::Variant(_) => UNKNOWN,
            };
        }
        origin
    }

    /// `sources` contains only compiler-owned metadata factories, proved
    /// separately; an arbitrary user call never manufactures provenance.
    pub fn analyze(
        &mut self,
        pool: &InternPool,
        types: (Option<Ty>, Option<Ty>, bool),
        type_hash: &dyn Fn(Ty) -> Hash128,
        body: &Body,
        params: &[Origin],
        sources: &HashMap<(hd_base::DefId, TyList), Origin>,
    ) -> Vec<Origin> {
        crate::work::fact_work(|work| work.proof_rows += 2 * body.len() as u64);
        let (items_ty, facts_ty, factory) = types;
        let stores = LocalStores::new(body);
        let mut locals = vec![UNKNOWN; body.local_ty.len()];
        for (&local, &origin) in hd_tir::own::params(body).iter().zip(params) {
            locals[local as usize] = origin;
        }
        // Compute aliases once. A mutable reference, partial store, or
        // collection mutation poisons its root for the whole proof.
        let mut roots = vec![None; body.len()];
        let mut alias = vec![None; locals.len()];
        let mut changed = vec![false; locals.len()];
        let mut captured = vec![false; locals.len()];
        for local in &body.cap_local {
            captured[local.idx()] = true;
        }
        for (i, (bad, &flags)) in changed.iter_mut().zip(&body.local_flags).enumerate() {
            *bad = captured[i] && flags & hd_tir::ir::local_flags::CAPTURED_ASSIGNED != 0;
        }
        for i in 0..body.len() {
            #[cfg(test)]
            {
                self.work += 1;
            }
            let [a, b] = body.data[i];
            roots[i] = match body.tags[i] {
                Tag::Read | Tag::Ref => body.decode_place(a).and_then(|p| match p.root {
                    PlaceRoot::Local(l) => Some(alias[l.idx()].unwrap_or(l.idx())),
                    PlaceRoot::Value(v) => roots.get(v.0 as usize).copied().flatten(),
                    _ => None,
                }),
                Tag::Coerce => roots.get(a as usize).copied().flatten(),
                Tag::Block => roots.get(b as usize).copied().flatten(),
                _ => None,
            };
            if let Some((local, whole)) = body.stored_local(i) {
                if whole && stores.unique(local.idx()) == Some(b) {
                    alias[local.idx()] = roots.get(b as usize).copied().flatten();
                } else {
                    changed[local.idx()] = true;
                    if let Some(root) = alias[local.idx()] {
                        changed[root] = true;
                    }
                }
            }
            let mutates = body.tags[i] == Tag::Ref && b & ref_word::MUT != 0;
            if mutates && let Some(root) = roots[i] {
                changed[root] = true;
            }
            if body.tags[i] == Tag::Intrinsic
                && let Some(&receiver) = body.record(b).first()
                && hd_tir::ir::IntrinsicOp::from_u32(a).is_some_and(|op| {
                    matches!(
                        op,
                        hd_tir::ir::IntrinsicOp::ListPush
                            | hd_tir::ir::IntrinsicOp::ListFill
                            | hd_tir::ir::IntrinsicOp::ListReserve
                            | hd_tir::ir::IntrinsicOp::MapSet
                            | hd_tir::ir::IntrinsicOp::MapRemove
                    )
                })
                && let Some(root) = roots.get(receiver as usize).copied().flatten()
            {
                changed[root] = true;
            }
        }
        for (local, changed) in locals.iter_mut().zip(&changed) {
            if *changed {
                *local = UNKNOWN;
            }
        }
        let mut values = vec![UNKNOWN; body.len()];
        let (from, breaks) = hd_tir::ir::buckets(body.len(), |i| {
            if body.tags[i] == Tag::Break {
                body.label_inst
                    .get(body.data[i][0] as usize)
                    .copied()
                    .unwrap_or(NONE)
            } else {
                NONE
            }
        });
        for i in 0..body.len() {
            #[cfg(test)]
            {
                self.work += 1;
            }
            let [a, b] = body.data[i];
            let value = |v: u32| values.get(v as usize).copied().unwrap_or(UNKNOWN);
            let origin = match body.tags[i] {
                Tag::Read | Tag::Ref => {
                    let origin = body.decode_place(a).map_or(UNKNOWN, |p| {
                        let root = match p.root {
                            PlaceRoot::Local(l) => locals[l.idx()],
                            PlaceRoot::Value(v) => value(v.0),
                            _ => UNKNOWN,
                        };
                        self.project(body, root, &p.proj)
                    });
                    if body.tags[i] == Tag::Ref {
                        // Metadata factories have finite source-owned shapes.
                        // Ordinary constructors may build recursively linked
                        // aggregates: do not expand those heap graphs into
                        // infinitely growing specialization contexts. Facts, fact lists
                        // and reference-to-reference aliases are nonrecursive.
                        let alias = match pool.get(body.ty[i]) {
                            TyData::Ref { inner, .. } => {
                                Some(inner) == facts_ty
                                    || Some(inner) == items_ty
                                    || matches!(pool.get(inner), TyData::Ref { .. })
                            }
                            _ => false,
                        };
                        if factory || alias {
                            self.reference(origin)
                        } else {
                            UNKNOWN
                        }
                    } else {
                        origin
                    }
                }
                Tag::NewStruct | Tag::NewTuple => {
                    self.parts(body.record(b).iter().map(|&v| value(v)).collect())
                }
                Tag::NewList if a == NONE && items_ty == Some(body.ty[i]) => {
                    self.items(&body.record(b).iter().map(|&v| value(v)).collect::<Vec<_>>())
                }
                Tag::Block => {
                    let exits = breaks[from[i] as usize..from[i + 1] as usize]
                        .iter()
                        .map(|&k| value(body.data[k as usize][1]));
                    let mut exits = (b != NONE).then(|| value(b)).into_iter().chain(exits);
                    let first = exits.next().unwrap_or(UNKNOWN);
                    if exits.all(|o| o == first) {
                        first
                    } else {
                        UNKNOWN
                    }
                }
                Tag::Scope => value(a),
                Tag::Coerce
                    if body.record(b).first() == Some(&(Coercion::RefToTraitValue as u32)) =>
                {
                    match body.value_ty(a).map(|t| pool.get(t)) {
                        Some(TyData::Ref { inner, .. })
                            if inner != Ty::POISON
                                && !pool.has_param(inner)
                                && !pool.has_assoc(inner)
                                && !pool.has_opaque(inner) =>
                        {
                            self.dynamic(type_hash, inner)
                        }
                        _ => UNKNOWN,
                    }
                }
                Tag::Coerce if body.same_value_coercion(i) => value(a),
                Tag::RefDyn => value(a),
                Tag::Call => body
                    .callee(i)
                    .and_then(|c| match c {
                        hd_tir::ir::Callee::Item { def, targs } => {
                            sources.get(&(def, targs)).copied()
                        }
                        hd_tir::ir::Callee::TraitMethod { .. } => None,
                    })
                    .unwrap_or(UNKNOWN),
                Tag::DefaultCall => {
                    let r = body.record(a);
                    r.first()
                        .zip(r.get(1))
                        .and_then(|(&d, &t)| {
                            sources
                                .get(&(hd_base::DefId::from_raw(d), TyList(t)))
                                .copied()
                        })
                        .unwrap_or(UNKNOWN)
                }
                _ => UNKNOWN,
            };
            if let Some((local, true)) = body.stored_local(i)
                && !changed[local.idx()]
                && stores.unique(local.idx()) == Some(b)
            {
                locals[local.idx()] = value(b);
            }
            values[i] = origin;
        }
        values
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_tir::ir::{BodyKind, Place, TirBuilder, local_flags};

    fn facts(origins: &mut Origins) -> Origin {
        let dynamic = origins.dynamic(&|t| Hash128(u128::from(t.0)), Ty::I32);
        let items = origins.items(&[dynamic]);
        origins.parts(vec![items])
    }

    fn body(width: usize, depth: usize, mutable: bool) -> Body {
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let syn = NodeIdx::NONE;
        let p = b.local(Ty::I32, Symbol::from_raw(0), local_flags::PARAM, syn);
        let block = b.open_block();
        let mut last = b.get(p, Ty::I32, syn);
        for _ in 0..width {
            let mut value = b.get(p, Ty::I32, syn);
            for _ in 0..depth {
                let values = b.refs_record(&[value, value]);
                value = b.emit(Tag::NewTuple, NONE, values, Ty::I32, syn);
            }
            last = value;
        }
        if mutable {
            let at = b.place(&Place::local(p));
            b.emit(Tag::Ref, at, ref_word::MUT, Ty::I32, syn);
        }
        let root = b.close_block(block, Some(last), Ty::I32, syn);
        b.finish(root, &[]).expect("structural TIR")
    }

    #[test]
    fn repeated_pair_dags_share_nodes_and_proof_work_is_linear() {
        for width in [100, 1_000] {
            let pool = InternPool::default();
            let mut origins = Origins::default();
            let fact = facts(&mut origins);
            let before = origins.nodes.len();
            let body = body(width, 20, false);
            let values = origins.analyze(
                &pool,
                (None, None, false),
                &|t| Hash128(u128::from(t.0)),
                &body,
                &[fact],
                &HashMap::default(),
            );
            let root = values[body.sub_root[0] as usize];
            assert!(origins.contains_facts(root));
            assert_eq!(origins.nodes.len() - before, 20);
            // Two body scans, two operand words per Pair, one initial fact
            // field. Neither 2^depth paths nor width^2 comparisons occur.
            assert_eq!(origins.work, 2 * body.len() + width * 20 * 2 + 1);
            let mut leaf = root;
            for _ in 0..20 {
                assert_eq!(origins.field(leaf, 0), origins.field(leaf, 1));
                leaf = origins.field(leaf, 0);
            }
            let want = origins.type_identity(&|t| Hash128(u128::from(t.0)), Ty::I32);
            assert_eq!(origins.find(leaf, want), Some(Some(0)));
        }
    }

    #[test]
    fn mutable_roots_are_unknown_even_before_the_mutation() {
        let pool = InternPool::default();
        let mut origins = Origins::default();
        let fact = facts(&mut origins);
        let body = body(1, 2, true);
        let values = origins.analyze(
            &pool,
            (None, None, false),
            &|t| Hash128(u128::from(t.0)),
            &body,
            &[fact],
            &HashMap::default(),
        );
        assert_eq!(values[body.sub_root[0] as usize], UNKNOWN);
    }

    #[test]
    fn borrowing_the_known_fact_list_keeps_the_emptiness_proof() {
        let pool = InternPool::default();
        let reference = pool.reference(Ty::I32, false, false);
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let p = b.local(Ty::I32, Symbol::NONE, local_flags::PARAM, NodeIdx::NONE);
        let block = b.open_block();
        let place = b.place(&Place::local(p));
        let borrow = b.emit(Tag::Ref, place, ref_word::LOCAL, reference, NodeIdx::NONE);
        let root = b.close_block(block, Some(borrow), reference, NodeIdx::NONE);
        let body = b.finish(root, &[]).expect("list borrow TIR");
        let mut origins = Origins::default();
        let empty = origins.items(&[]);
        let values = origins.analyze(
            &pool,
            (Some(Ty::I32), None, false),
            &|t| Hash128(u128::from(t.0)),
            &body,
            &[empty],
            &HashMap::default(),
        );
        assert_eq!(
            origins.items_empty(values[body.sub_root[0] as usize]),
            Some(true)
        );
    }

    #[test]
    fn user_reference_constructors_do_not_grow_recursive_context_shapes() {
        let pool = InternPool::default();
        let node = pool.intern_ty(&TyData::Adt(
            hd_types::AdtId::Declared(DefId::from_raw(77)),
            TyList::EMPTY,
        ));
        let reference = pool.reference(node, false, false);
        let mut origins = Origins::default();
        let facts = facts(&mut origins);
        let context = origins.parts(vec![facts]);
        let before = origins.nodes.len();
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let p = b.local(node, Symbol::from_raw(0), local_flags::PARAM, NodeIdx::NONE);
        let block = b.open_block();
        let mut value = b.get(p, node, NodeIdx::NONE);
        let facts = b.field(value, 0, Ty::I32, NodeIdx::NONE);
        for i in 0..1_000 {
            let held = b.local(node, Symbol::from_raw(i + 1), 0, NodeIdx::NONE);
            b.set(held, value, NodeIdx::NONE);
            let place = b.place(&Place::local(held));
            let previous = b.emit(Tag::Ref, place, ref_word::LOCAL, reference, NodeIdx::NONE);
            let fields = b.refs_record(&[facts, previous]);
            value = b.emit(Tag::NewStruct, NONE, fields, node, NodeIdx::NONE);
        }
        let root = b.close_block(block, Some(value), node, NodeIdx::NONE);
        let body = b.finish(root, &[]).expect("recursive carrier TIR");
        let values = origins.analyze(
            &pool,
            (None, Some(Ty::I32), false),
            &|t| Hash128(u128::from(t.0)),
            &body,
            &[context],
            &HashMap::default(),
        );
        assert_eq!(values[body.sub_root[0] as usize], context);
        assert_eq!(origins.nodes.len(), before);
    }

    #[test]
    fn an_empty_known_fact_list_differs_from_unknown_and_incomplete_lists() {
        let mut origins = Origins::default();
        let empty = origins.items(&[]);
        let empty = origins.parts(vec![empty]);
        assert_eq!(origins.find(empty, u32::MAX), Some(None));
        assert_eq!(origins.find(UNKNOWN, u32::MAX), None);
        let incomplete = origins.items(&[UNKNOWN]);
        let incomplete = origins.parts(vec![incomplete]);
        assert_eq!(origins.find(incomplete, u32::MAX), None);
    }

    #[test]
    fn context_hashes_do_not_depend_on_origin_allocation_order() {
        let mut a = Origins::default();
        let a_fact = facts(&mut a);
        let mut b = Origins::default();
        b.items(&[]);
        let b_fact = facts(&mut b);
        assert_ne!(a_fact, b_fact);
        assert_eq!(
            a.signature(&[a_fact, UNKNOWN]),
            b.signature(&[b_fact, UNKNOWN])
        );
    }

    #[test]
    fn canonical_identity_distinguishes_closure_arguments_captures_signature_and_writes() {
        let pool = InternPool::default();
        let memo = std::cell::RefCell::new(crate::layout::CanonMemo::default());
        let fingerprint = |ty| {
            crate::layout::canon(
                &pool,
                &|d| Hash128(u128::from(d.raw())),
                &mut memo.borrow_mut(),
                ty,
            )
        };
        let signature = |result| {
            pool.intern_ty(&TyData::Fn {
                params: TyList::EMPTY,
                result,
                row: hd_types::RowId::EMPTY,
                suspends: false,
                inputs: hd_types::Inputs::Fixed,
                deps: hd_types::FnDeps::NONE,
            })
        };
        let make = |arg, capture, result, writes| {
            pool.intern_ty(&TyData::Closure {
                item: DefId::from_raw(7),
                sub: 1,
                args: pool.list(&[arg]),
                sig: signature(result),
                captures: pool.list(&[capture]),
                writes,
            })
        };
        let types = [
            make(Ty::I32, Ty::I32, Ty::I32, false),
            make(Ty::STRING, Ty::I32, Ty::I32, false),
            make(Ty::I32, Ty::STRING, Ty::I32, false),
            make(Ty::I32, Ty::I32, Ty::STRING, false),
            make(Ty::I32, Ty::I32, Ty::I32, true),
        ];
        let mut origins = Origins::default();
        let entries: Vec<_> = types
            .iter()
            .map(|&ty| origins.dynamic(&fingerprint, ty))
            .collect();
        let items = origins.items(&entries);
        let facts = origins.parts(vec![items]);
        for (slot, ty) in types.into_iter().enumerate() {
            let want = origins.type_identity(&fingerprint, ty);
            assert_eq!(origins.find(facts, want), Some(Some(slot)));
        }
    }

    #[test]
    fn canonical_identity_erases_dependencies_orders_rows_and_shares_type_dags() {
        let pool = InternPool::default();
        let memo = std::cell::RefCell::new(crate::layout::CanonMemo::default());
        let calls = std::cell::Cell::new(0);
        let fingerprint = |ty| {
            calls.set(calls.get() + 1);
            crate::layout::canon(
                &pool,
                &|d| Hash128(u128::from(d.raw())),
                &mut memo.borrow_mut(),
                ty,
            )
        };
        let r = pool.reference(Ty::I32, false, false);
        let (a, b) = (
            pool.bare_trait(DefId::from_raw(11)),
            pool.bare_trait(DefId::from_raw(12)),
        );
        let function = |keys, deps| {
            pool.intern_ty(&TyData::Fn {
                params: pool.list(&[r]),
                result: r,
                row: pool.row(&hd_types::RowData {
                    keys,
                    params: vec![],
                }),
                suspends: false,
                inputs: hd_types::Inputs::Fixed,
                deps,
            })
        };
        let x = function(vec![a, b], pool.types().fn_deps(&[1], &[1]));
        let y = function(vec![b, a], hd_types::FnDeps::NONE);
        let mut origins = Origins::default();
        assert_eq!(
            origins.type_identity(&fingerprint, x),
            origins.type_identity(&fingerprint, y)
        );
        let mut shared = Ty::I32;
        for _ in 0..20 {
            shared = pool.product(pool.list(&[shared, shared]), None);
        }
        let id = origins.type_identity(&fingerprint, shared);
        let before = calls.get();
        assert_eq!(origins.type_identity(&fingerprint, shared), id);
        assert_eq!(
            calls.get(),
            before,
            "warm identity reuses its canonical digest"
        );
    }

    struct Graph {
        pool: InternPool,
        depth: u32,
        cyclic: bool,
        visits: std::cell::Cell<u32>,
    }

    fn factory(def: DefId, callee: Option<DefId>, width: usize) -> Body {
        use hd_tir::ir::{Callee, Providers};
        let mut b = TirBuilder::new(def, BodyKind::Fact);
        let block = b.open_block();
        let mut tail = b.const_value(Ty::I32, 0);
        for _ in 0..width {
            tail = if let Some(def) = callee {
                b.call(
                    &Callee::Item {
                        def,
                        targs: TyList::EMPTY,
                    },
                    &[],
                    Providers::None,
                    Ty::I32,
                    NodeIdx::NONE,
                )
            } else {
                let fields = b.refs_record(&[]);
                b.emit(Tag::NewList, NONE, fields, Ty::I32, NodeIdx::NONE)
            };
        }
        let root = b.close_block(block, Some(tail), Ty::I32, NodeIdx::NONE);
        b.finish(root, &[]).expect("factory TIR")
    }

    impl SourceEnv for Graph {
        fn fact_pool(&self) -> &InternPool {
            &self.pool
        }
        fn fact_items_type(&self) -> Option<Ty> {
            Some(Ty::I32)
        }
        fn fact_type_hash(&self, ty: Ty) -> Hash128 {
            Hash128(u128::from(ty.0))
        }
        fn fact_source(&self, def: DefId, _: TyList) -> Option<Body> {
            self.visits.set(self.visits.get() + 1);
            let target = if def.raw() == 0 {
                self.cyclic.then_some(DefId::from_raw(self.depth))
            } else {
                Some(DefId::from_raw(def.raw() - 1))
            };
            Some(factory(def, target, 1))
        }
    }

    #[test]
    fn factory_graphs_share_wide_requests_and_do_not_recurse_natively() {
        for (width, depth, cyclic) in [(1_000, 20, false), (1, 20_000, false), (1, 20_000, true)] {
            let graph = Graph {
                pool: InternPool::default(),
                depth,
                cyclic,
                visits: std::cell::Cell::new(0),
            };
            let root = factory(
                DefId::from_raw(depth + 1),
                Some(DefId::from_raw(depth)),
                width,
            );
            let mut origins = Origins::default();
            let mut sources = HashMap::default();
            prepare_sources(&mut origins, &mut sources, &graph, &root);
            assert_eq!(graph.visits.get(), depth + 1);
            assert_eq!(sources.len(), (depth + 1) as usize);
            let origin = sources[&(DefId::from_raw(depth), TyList::EMPTY)];
            assert_eq!(origins.items_empty(origin), (!cyclic).then_some(true));
            prepare_sources(&mut origins, &mut sources, &graph, &root);
            assert_eq!(
                graph.visits.get(),
                depth + 1,
                "warm proof reads no factory again"
            );
        }
    }
}
