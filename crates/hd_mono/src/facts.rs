//! Declaration-fact argument contexts, following LLVM `FunctionSpecialization`'s
//! argument signatures and separate clones. Values and their initializers stay
//! in the ordinary body. Only their immutable, exact-type shape crosses calls.
//!
//! cost: shapes are hash-consed DAGs: `Pair(x, x)` adds one node, not two expanded
//! trees. Each body is visited in topological order, O(instructions + operand
//! and projection words); mutable or multiply stored roots are unknown.

use hd_base::{Hash128, HashMap, StableHasher};
use hd_tir::ir::u32_of;
use hd_tir::ir::{
    Body, Callee, Coercion, LocalStores, NONE, PlaceRoot, Proj, Ref, Tag, Topology, ref_word,
};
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
    /// `FromListLiteral`'s `literal_with_capacity` and `literal_push`, by
    /// which a fact list is built ([`Builder`]).
    fn fact_builder(&self) -> Option<Builder> {
        None
    }
    fn fact_type_hash(&self, ty: Ty) -> Hash128;
    /// Whether `ty` is a member or variant handle (`Field`, `Variant`), or
    /// a shared reference to one or to its record: a pointer to the static
    /// record a generated factory builds, whose facts a proof can know.
    fn fact_handle_type(&self, _ty: Ty) -> bool {
        false
    }
    /// [`Builder::forwards`]: the start's instance at the fact list type
    /// and what it forwards to, whose call or copy a body the inliner has
    /// run over may hold in place of the start. Only a proof over such a
    /// body asks.
    fn fact_start_forwards(&self) -> std::sync::Arc<[(hd_base::DefId, TyList)]> {
        std::sync::Arc::new([])
    }
    /// [`Self::fact_shapes`] of an instance body the inliner has run
    /// over: its list start may be a call or a copy of the start's
    /// instance or of what it forwards to.
    fn inlined_fact_shapes(&self) -> Shapes {
        let mut shapes = self.fact_shapes(false);
        if let Some(builder) = &mut shapes.builder {
            builder.forwards = self.fact_start_forwards();
        }
        shapes
    }
    /// What a proof of a body reads besides it, `factory` for a metadata
    /// factory's own body.
    fn fact_shapes(&self, factory: bool) -> Shapes {
        Shapes {
            items: self.fact_items_type(),
            facts: self.fact_value_type(),
            factory,
            builder: self.fact_builder(),
        }
    }
}

/// The list protocol a fact list is built by (`std-iter.literal.traits`):
/// the trait methods that start a list and add one item to it, and
/// `forwards`, the start's instance at the fact list type and the calls
/// it gives its result by, outermost first. Each returns exactly the
/// start's value, the same empty list, so a call of one starts a list,
/// and so does the root of an inlined copy of one, which the copy's
/// provenance names ([`Body::inlined`]), however deep the copies nest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Builder {
    pub start: hd_base::DefId,
    pub push: hd_base::DefId,
    pub forwards: std::sync::Arc<[(hd_base::DefId, TyList)]>,
}

/// The call `body` gives its result by: its root's value, through blocks
/// and inlined calls' copies, when that is a call of an item whose one
/// argument is the body's first parameter as it came. `None` for any
/// other body.
#[must_use]
pub fn forwarded_call(body: &Body) -> Option<(hd_base::DefId, TyList)> {
    let param = *hd_tir::own::params(body).first()?;
    let mut v = *body.sub_root.first()?;
    loop {
        let i = v as usize;
        v = match body.tags.get(i)? {
            Tag::Block if body.data[i][1] != NONE => body.data[i][1],
            Tag::Scope => body.wrapper_value(i)?,
            Tag::Call => break,
            _ => return None,
        };
        Ref(v).as_inst()?;
    }
    let i = v as usize;
    let Some(Callee::Item { def, targs }) = hd_tir::inline::plain_call(body, i) else {
        return None;
    };
    let &[arg] = body.call_args(i) else {
        return None;
    };
    let a = Ref(arg).as_inst()?.0 as usize;
    (body.tags[a] == Tag::Read
        && body
            .local_read(a)
            .is_some_and(|l| l.idx() == param as usize)
        && (0..body.len()).all(|k| {
            body.stored_local(k)
                .is_none_or(|(l, _)| l.idx() != param as usize)
        }))
    .then_some((def, targs))
}

impl hd_tir::replay::Put for Builder {
    fn put(&self, s: &mut hd_tir::replay::Sink<'_>) {
        (self.start, self.push, &self.forwards).put(s);
    }
}

impl hd_tir::replay::Put for Shapes {
    fn put(&self, s: &mut hd_tir::replay::Sink<'_>) {
        (self.items, self.facts, self.factory, &self.builder).put(s);
    }
}

impl Builder {
    /// The anchors of `body`'s calls that were copies of one of
    /// [`Self::forwards`]: each copy's frame names its callee and the
    /// anchor of the call it replaced, which its root wrapper keeps
    /// ([`Body::inlined`]). Cost: one pass over the frames.
    fn copies(&self, body: &Body) -> hd_base::HashSet<u32> {
        (body.inlined.frames.iter())
            .filter(|&&[_, _, callee, call]| {
                call != NONE && self.forwards.iter().any(|f| f.0.raw() == callee)
            })
            .map(|f| f[3])
            .collect()
    }

    /// Whether row `i` of `body` starts a list: a call of the start
    /// itself or of one of [`Self::forwards`], or the root `Scope` of an
    /// inlined copy of one of those, whose anchor is in `copies`
    /// ([`Self::copies`]).
    fn starts(&self, body: &Body, i: usize, copies: &hd_base::HashSet<u32>) -> bool {
        match body.tags[i] {
            Tag::Call => match body.callee(i) {
                Some(Callee::TraitMethod { method, .. }) => method == self.start,
                Some(Callee::Item { def, targs }) => self.forwards.contains(&(def, targs)),
                None => false,
            },
            Tag::Scope => !copies.is_empty() && copies.contains(&body.anchor(u32_of(i))),
            _ => false,
        }
    }
}

/// What [`Origins::analyze`] reads besides the body: the fact list type
/// and the facts type, whether the body is a metadata factory's, and the
/// protocol fact lists are built by.
#[derive(Clone, Debug, Default)]
pub struct Shapes {
    pub items: Option<Ty>,
    pub facts: Option<Ty>,
    pub factory: bool,
    pub builder: Option<Builder>,
}

/// A specialized body and the exact dynamic types proven for its SSA values.
/// Row numbers refer to the final owned body, after any argument promotion.
pub struct Folded {
    pub body: std::sync::Arc<Body>,
    pub concrete: Vec<(u32, Ty)>,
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
    prepare_sources_with(origins, sources, env, body, &mut |_| {});
}

/// Like [`prepare_sources`], with a local simplification on the private
/// factory copy before reading its facts. No executable body changes.
pub fn prepare_sources_with(
    origins: &mut Origins,
    sources: &mut HashMap<(hd_base::DefId, TyList), Origin>,
    env: &dyn SourceEnv,
    body: &Body,
    simplify: &mut dyn FnMut(&mut Body),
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
                &env.fact_shapes(true),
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
        let Some(mut source) = env.fact_source(key.0, key.1) else {
            sources.insert(key, UNKNOWN);
            visiting.remove(&key);
            continue;
        };
        simplify(&mut source);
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

/// Whether `body` starts a fact list by the list protocol, an origin
/// [`Origins::analyze`] makes with no parameter or factory to start from.
/// Cost: one tag read per instruction, one callee read per call.
#[must_use]
pub fn starts_fact_list(body: &Body, shapes: &Shapes) -> bool {
    let (Some(builder), Some(items)) = (&shapes.builder, shapes.items) else {
        return false;
    };
    let copies = builder.copies(body);
    (0..body.len()).any(|i| body.ty[i] == items && builder.starts(body, i, &copies))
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
    Literal(u32, Ty, Vec<LiteralField>),
}

/// An exact fact field. String indices belong to this proof until
/// [`Origins::copy_field`] gives them a destination in the caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LiteralField {
    Bits(Ty, u64),
    Text(usize),
}

#[derive(Default)]
pub struct Origins {
    local_literals: bool,
    // Payload string slots are local to this proof. Hash their text once,
    // never the order in which the proof visited their factories.
    strings: Vec<(Box<str>, Hash128)>,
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
    /// Only local folding tracks payloads. Mono context keys remain type-only.
    #[must_use]
    pub fn for_local_folding() -> Self {
        Self {
            local_literals: true,
            ..Self::default()
        }
    }

    /// A fully literal record from a declaration factory. Remap each
    /// source string once, even across repeated references to its slot.
    fn literal(
        &mut self,
        pool: &InternPool,
        type_hash: &dyn Fn(Ty) -> Hash128,
        body: &Body,
        i: usize,
        strings: &mut HashMap<u64, usize>,
    ) -> Option<Origin> {
        let args = body.record(body.data[i][1]);
        let mut fields = Vec::with_capacity(args.len());
        for &arg in args {
            if arg & Ref::CONST_BIT == 0 {
                return None;
            }
            let &(ty, bits) = body.consts.get((arg & !Ref::CONST_BIT) as usize)?;
            if !matches!(pool.get(ty), TyData::Prim(_)) {
                return None;
            }
            let field = if ty == Ty::STRING {
                let text = body.strings.get(usize::try_from(bits).ok()?)?;
                LiteralField::Text(*strings.entry(bits).or_insert_with(|| {
                    let id = self.strings.len();
                    let mut hash = StableHasher::new("fact-text-v1");
                    hash.str(text);
                    self.strings.push((text.clone(), hash.finish()));
                    id
                }))
            } else {
                LiteralField::Bits(ty, bits)
            };
            fields.push(field);
        }
        let ty = body.ty[i];
        let id = self.type_identity(type_hash, ty);
        let mut h = StableHasher::new("local-fact-literal-v2");
        h.hash(self.type_hashes[id as usize]);
        h.len(fields.len());
        for &field in &fields {
            match field {
                LiteralField::Text(at) => {
                    h.hash(type_hash(Ty::STRING));
                    h.hash(self.strings[at].1);
                }
                LiteralField::Bits(t, bits) => {
                    h.hash(type_hash(t));
                    h.u64(bits);
                }
            }
        }
        Some(self.intern(Node::Literal(id, ty, fields), h.finish()))
    }

    /// Copy an origin field to a caller. All reads of the same source
    /// string share one destination slot. Scalar bits need no translation.
    #[must_use]
    pub fn copy_field(
        &self,
        field: LiteralField,
        body: &mut Body,
        copied: &mut HashMap<usize, u64>,
    ) -> (Ty, u64) {
        match field {
            LiteralField::Bits(ty, bits) => (ty, bits),
            LiteralField::Text(at) => {
                let index = *copied.entry(at).or_insert_with(|| {
                    crate::work::fact_work(|work| work.copied_fact_strings += 1);
                    let index = body.strings.len() as u64;
                    body.strings.push(self.strings[at].0.clone());
                    index
                });
                (Ty::STRING, index)
            }
        }
    }

    /// Borrow the exact payload at the first matching slot. Never use
    /// the bits for another type, even one with the same erased identity.
    #[must_use]
    pub fn literal_fields(&self, origin: Origin, slot: usize, want: Ty) -> Option<&[LiteralField]> {
        let Node::Items(items) = self.nodes.get(self.shared_items(origin) as usize)? else {
            return None;
        };
        let Node::Literal(_, ty, fields) = self.nodes.get(*items.get(slot)? as usize)? else {
            return None;
        };
        (*ty == want).then_some(fields)
    }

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

    pub(crate) fn dynamic(&mut self, type_hash: &dyn Fn(Ty) -> Hash128, ty: Ty) -> Origin {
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

    /// The slot of the fact of type number `want` among the facts at
    /// `origin`, a `Facts` value or a reference to one: `None` when the
    /// facts are unknown, `Some(None)` when none has that type.
    #[must_use]
    pub fn find(&self, origin: Origin, want: u32) -> Option<Option<usize>> {
        self.slots
            .get(&self.shared_items(origin))?
            .as_ref()
            .map(|slots| slots.get(&want).copied())
    }

    #[must_use]
    pub fn items_empty(&self, origin: Origin) -> Option<bool> {
        self.items_length(origin).map(|n| n == 0)
    }

    #[must_use]
    pub fn items_length(&self, origin: Origin) -> Option<usize> {
        // The list itself, or a reference to it: a `*List` field's value
        // and a borrow of either.
        let mut origin = origin;
        while let Some(Node::Reference(inner)) = self.nodes.get(origin as usize) {
            origin = *inner;
        }
        match self.nodes.get(origin as usize)? {
            Node::Items(items) => Some(items.len()),
            _ => None,
        }
    }

    /// The fact list a lookup on the `Facts` at `origin`, or a borrow of
    /// it, reads ([`Self::shared_items`]).
    #[must_use]
    pub fn read_list(&self, origin: Origin) -> Origin {
        self.shared_items(origin)
    }

    /// Whether `list` is a known fact list whose items are all literal
    /// records, so reading it evaluates no fact expression.
    #[must_use]
    pub fn literal_list(&self, list: Origin) -> bool {
        match self.nodes.get(list as usize) {
            Some(Node::Items(items)) => items
                .iter()
                .all(|&i| matches!(self.nodes.get(i as usize), Some(Node::Literal(..)))),
            _ => false,
        }
    }

    /// The fact list of the `Facts` at `origin`, or of the one it
    /// borrows: the list its `items` field refers to, which every copy
    /// of the `Facts` shares (`annot.structure.reference-facts`).
    fn shared_items(&self, origin: Origin) -> Origin {
        let through = |o: Origin| match self.nodes.get(o as usize) {
            Some(Node::Reference(inner)) => *inner,
            _ => o,
        };
        through(self.field(through(origin), 0))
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
            Node::Dynamic(ty) | Node::Literal(ty, ..) => Some(*ty),
            _ => None,
        }
    }

    fn project(&self, mut origin: Origin, path: &[Proj]) -> Origin {
        for step in path {
            origin = match step {
                Proj::Field(field) => self.field(origin, *field as usize),
                Proj::Deref => match self.nodes.get(origin as usize) {
                    Some(Node::Reference(inner)) => *inner,
                    _ => UNKNOWN,
                },
                Proj::Variant(_) => UNKNOWN,
            };
        }
        origin
    }

    /// `sources` contains only compiler-owned metadata factories, proved
    /// separately; an arbitrary user call never manufactures provenance.
    ///
    /// A fact list is the items its builder was given: the start call's
    /// list at the fact list type, then the items of the pushes
    /// [`built_lists`] finds on its local, in order.
    pub fn analyze(
        &mut self,
        pool: &InternPool,
        shapes: &Shapes,
        type_hash: &dyn Fn(Ty) -> Hash128,
        body: &Body,
        params: &[Origin],
        sources: &HashMap<(hd_base::DefId, TyList), Origin>,
    ) -> Vec<Origin> {
        self.analyze_loads(pool, shapes, type_hash, (body, None), params, sources)
    }

    pub(crate) fn analyze_loads(
        &mut self,
        pool: &InternPool,
        shapes: &Shapes,
        type_hash: &dyn Fn(Ty) -> Hash128,
        (body, env): (&Body, Option<&dyn crate::ProgramEnv>),
        params: &[Origin],
        sources: &HashMap<(hd_base::DefId, TyList), Origin>,
    ) -> Vec<Origin> {
        let scalars = std::cell::OnceCell::new();
        crate::work::fact_work(|work| work.proof_rows += 2 * body.len() as u64);
        let (items_ty, facts_ty, factory) = (shapes.items, shapes.facts, shapes.factory);
        let stores = LocalStores::new(body);
        let copies = (shapes.builder.as_ref()).map_or_else(Default::default, |b| b.copies(body));
        let pushes = built_lists(body, &stores, shapes, &copies);
        let receiver = |i: usize| pushes.get(&u32_of(i)).is_some_and(|p| p.receiver);
        let lists: hd_base::HashSet<usize> = pushes.values().map(|p| p.local).collect();
        let mut locals = vec![UNKNOWN; body.local_ty.len()];
        for (&local, &origin) in hd_tir::own::params(body).iter().zip(params) {
            locals[local as usize] = origin;
        }
        // Compute aliases once. A mutable reference, partial store, or
        // collection mutation poisons its root for the whole proof.
        let shared_boxes = shared_boxes(pool, body);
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
            let mutates = body.tags[i] == Tag::Ref
                && b & ref_word::MUT != 0
                && !receiver(i)
                && !shared_boxes.contains(&u32_of(i));
            if mutates && let Some(root) = roots[i] {
                changed[root] = true;
            }
        }
        for (local, changed) in locals.iter_mut().zip(&changed) {
            if *changed {
                *local = UNKNOWN;
            }
        }
        let mut strings = HashMap::default();
        // Each built list's items so far, and whether its local's origin
        // lags them; a read brings it up to date.
        let mut built: HashMap<usize, (Vec<Origin>, bool)> = HashMap::default();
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
            if !built.is_empty()
                && matches!(body.tags[i], Tag::Read | Tag::Ref)
                && let Some(PlaceRoot::Local(l)) = body.decode_place(a).map(|p| p.root)
                && let Some((items, lags)) = built.get_mut(&l.idx())
                && *lags
            {
                *lags = false;
                locals[l.idx()] = self.items(items);
            }
            let value = |v: u32| values.get(v as usize).copied().unwrap_or(UNKNOWN);
            let origin = match body.tags[i] {
                // A push's receiver lends the list to the push alone.
                Tag::Ref if receiver(i) => UNKNOWN,
                Tag::Read | Tag::Ref => {
                    let origin = body.decode_place(a).map_or(UNKNOWN, |p| {
                        let root = match p.root {
                            PlaceRoot::Local(l) => locals[l.idx()],
                            PlaceRoot::Value(v) => value(v.0),
                            _ => UNKNOWN,
                        };
                        self.project(root, &p.proj)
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
                Tag::NewStruct
                    if self.local_literals
                        && factory
                        && body.kind == hd_tir::BodyKind::Fact
                        && let Some(lit) = self.literal(pool, type_hash, body, i, &mut strings) =>
                {
                    lit
                }
                Tag::NewStruct | Tag::NewTuple => {
                    self.parts(body.record(b).iter().map(|&v| value(v)).collect())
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
                // An inlined copy of the start starts its list as the call
                // did, whatever its copied rows build.
                Tag::Scope
                    if items_ty == Some(body.ty[i])
                        && (shapes.builder.as_ref())
                            .is_some_and(|bd| bd.starts(body, i, &copies)) =>
                {
                    self.items(&[])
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
                            let payload = self.dereference(value(a));
                            if matches!(self.nodes.get(payload as usize),Some(Node::Literal(_,ty,_)) if *ty==inner)
                            {
                                payload
                            } else {
                                self.dynamic(type_hash, inner)
                            }
                        }
                        _ => UNKNOWN,
                    }
                }
                Tag::Coerce if body.same_value_coercion(i) => value(a),
                Tag::RefDyn => value(a),
                Tag::Call if let Some(push) = pushes.get(&u32_of(i)) => {
                    let item = value(push.item);
                    if let Some((items, lags)) = built.get_mut(&push.local) {
                        items.push(item);
                        *lags = true;
                    }
                    UNKNOWN
                }
                Tag::Call
                    if items_ty == Some(body.ty[i])
                        && (shapes.builder.as_ref())
                            .is_some_and(|bd| bd.starts(body, i, &copies)) =>
                {
                    self.items(&[])
                }
                Tag::Call
                    if let (Some(env), Some(items)) = (env, items_ty)
                        && let Some((local, slot)) =
                            indexed(env, body, i, (pool, items), (&from, &breaks), &scalars) =>
                {
                    let list = self.dereference(locals[local]);
                    if let Some(Node::Items(elements)) = self.nodes.get(list as usize)
                        && let Some(&item) = elements.get(slot)
                    {
                        self.reference(item)
                    } else {
                        UNKNOWN
                    }
                }
                Tag::Call => match body.callee(i) {
                    Some(Callee::Item { def, targs }) => {
                        sources.get(&(def, targs)).copied().unwrap_or(UNKNOWN)
                    }
                    _ => UNKNOWN,
                },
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
                if lists.contains(&local.idx()) {
                    built.insert(local.idx(), (Vec::new(), false));
                }
            }
            values[i] = origin;
        }
        values
    }
}

/// The `box(v)` objects only ever read: a counted `*mut` of a whole local,
/// as `box` makes (`ref.box.new`), whose one use weakens it to a shared
/// counted reference. No write can reach the object through it, so it
/// does not change the local's value. Any other use (passed on, stored,
/// written through) leaves it a mutable borrow like any other.
///
/// Cost: none for a body without such a weakening; otherwise one operand
/// scan of the body.
fn shared_boxes(pool: &InternPool, body: &Body) -> hd_base::HashSet<u32> {
    let counted_ref = |r: usize, mutable: bool| matches!(pool.get(body.ty[r]), TyData::Ref { counted: true, mutable: m, .. } if m == mutable);
    let mut boxes: HashMap<u32, u32> = (0..body.len())
        .filter(|&i| {
            body.tags[i] == Tag::Coerce
                && body.record(body.data[i][1]).first() == Some(&(Coercion::Weaken as u32))
                && counted_ref(i, false)
        })
        .filter_map(|i| {
            let r = body.data[i][0];
            let at = r as usize;
            (Ref(r).as_inst().is_some()
                && body.tags.get(at) == Some(&Tag::Ref)
                && body.data[at][1] & ref_word::MUT != 0
                && counted_ref(at, true)
                && body
                    .decode_place(body.data[at][0])
                    .is_some_and(|p| matches!(p.root, PlaceRoot::Local(_)) && p.proj.is_empty()))
            .then_some((r, 0))
        })
        .collect();
    if boxes.is_empty() {
        return hd_base::HashSet::default();
    }
    let mut operands = Vec::new();
    for i in 0..body.len() {
        hd_tir::own::operands(body, i, &mut operands);
        for o in &operands {
            if let Some(n) = boxes.get_mut(&o.value) {
                *n += 1;
            }
        }
    }
    boxes
        .into_iter()
        .filter(|&(_, n)| n == 1)
        .map(|(r, _)| r)
        .collect()
}

/// One `literal_push` onto a list [`built_lists`] follows, keyed by its
/// call and by its receiver's `&mut`.
#[derive(Clone, Copy)]
struct Push {
    local: usize,
    item: u32,
    receiver: bool,
}

/// The pushes of the lists built in place by the list protocol: a local
/// whose one store is the start call at the fact list type, then
/// `literal_push` calls whose receiver is `&mut` of the whole local. Each
/// push is in the store's own block and after it, so it runs once, in
/// order, while the local lives. Any other `&mut` of the local makes it
/// unknown, as for any local. Keyed by call and by receiver.
///
/// Cost: O(instructions) with one call record per call; the topology is
/// built only for a body with a candidate push.
fn built_lists(
    body: &Body,
    stores: &LocalStores,
    shapes: &Shapes,
    copies: &hd_base::HashSet<u32>,
) -> HashMap<u32, Push> {
    let mut out = HashMap::default();
    let (Some(builder), Some(items)) = (&shapes.builder, shapes.items) else {
        return out;
    };
    let method = |i: usize| match body.callee(i) {
        Some(Callee::TraitMethod { method, .. }) => Some(method),
        _ => None,
    };
    let mut topo: Option<Topology> = None;
    for call in 0..body.len() {
        if body.tags[call] != Tag::Call || method(call) != Some(builder.push) {
            continue;
        }
        let &[receiver, item] = body.call_args(call) else {
            continue;
        };
        let r = receiver as usize;
        if body.tags.get(r) != Some(&Tag::Ref) || body.data[r][1] & ref_word::MUT == 0 {
            continue;
        }
        let Some(place) = body.decode_place(body.data[r][0]) else {
            continue;
        };
        let (PlaceRoot::Local(l), true) = (place.root, place.proj.is_empty()) else {
            continue;
        };
        let &[(store, start)] = &stores[l.idx()] else {
            continue;
        };
        // An inlined start's copy gives its value through its wrapper,
        // which is itself the start when its copy's frame names one.
        let mut start = start;
        while start != NONE
            && !builder.starts(body, start as usize, copies)
            && let Some(v) = body
                .wrapper_value(start as usize)
                .filter(|&v| Ref(v).as_inst().is_some())
        {
            start = v;
        }
        let started = start != NONE
            && builder.starts(body, start as usize, copies)
            && body.ty[start as usize] == items;
        if !started || store as usize > call {
            continue;
        }
        let topo = topo.get_or_insert_with(|| Topology::new(body));
        if topo.blk[store as usize] != topo.blk[call] {
            continue;
        }
        let push = Push {
            local: l.idx(),
            item,
            receiver: false,
        };
        out.insert(u32_of(call), push);
        out.insert(
            receiver,
            Push {
                receiver: true,
                ..push
            },
        );
    }
    out
}

/// List indexing in owned TIR borrows the element at a pointer offset.
/// As in `hd_opt::static_data::element`, require the exact buffer base and
/// an exact constant offset. Effects and the index bounds check stay.
/// The only extra forwarding here is a scope with one exit, introduced
/// by inlining the pointer helper.
fn indexed(
    env: &dyn crate::ProgramEnv,
    body: &Body,
    call: usize,
    (pool, items): (&InternPool, Ty),
    exits: (&[u32], &[u32]),
    scalars: &std::cell::OnceCell<Vec<Option<u64>>>,
) -> Option<(usize, usize)> {
    use hd_tir::ir::Root;
    let operation = |i: usize| {
        if body.tags[i] != Tag::Call {
            return None;
        }
        let Callee::Item { def, .. } = hd_tir::inline::plain_call(body, i)? else {
            return None;
        };
        env.intrinsic(def)
    };
    if body.call_args(call).len() != 1
        || !matches!(pool.get(body.ty[call]), TyData::Ref { mutable: false, .. })
        || operation(call).as_deref() != Some("ptr_ref")
    {
        return None;
    }
    let &[pointer] = body.call_args(call) else {
        return None;
    };
    let mut off = Ref(pointer).as_inst()?.0 as usize;
    if body.tags[off] == Tag::Scope {
        let block = body.data[off][0] as usize;
        let (from, breaks) = exits;
        let v = match (
            body.data[block][1],
            &breaks[from[block] as usize..from[block + 1] as usize],
        ) {
            (NONE, [k]) => body.data[*k as usize][1],
            (v, []) => v,
            _ => return None,
        };
        off = Ref(v).as_inst()?.0 as usize;
    }
    if operation(off).as_deref() != Some("ptr_offset") {
        return None;
    }
    let &[base, index] = body.call_args(off) else {
        return None;
    };
    let projection = |i: usize, tag: Tag| {
        if body.tags[i] != tag {
            return None;
        }
        let p = body.view(body.data[i][0]);
        (p.to - p.from == 2 && p.steps(body).eq([Proj::Deref, Proj::Field(0)])).then_some(p.root)
    };
    let Root::Value(buffer) = projection(Ref(base).as_inst()?.0 as usize, Tag::Read)? else {
        return None;
    };
    let Root::Local(list) = projection(buffer as usize, Tag::Ref)? else {
        return None;
    };
    if !matches!(pool.get(body.local_ty[list as usize]), TyData::Ref{inner,mutable:false,..} if inner==items)
    {
        return None;
    }
    let bits = if let Some(row) = Ref(index).as_inst() {
        scalars.get_or_init(|| crate::defaults::known_scalars(body, pool.target()))[row.0 as usize]?
    } else {
        body.consts.get((index & !Ref::CONST_BIT) as usize)?.1
    };
    Some((list as usize, usize::try_from(bits).ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_tir::ir::{BodyKind, Place, TirBuilder, local_flags};

    #[test]
    fn literal_text_is_remapped_once_per_factory_and_caller() {
        let pool = InternPool::default();
        let mut origins = Origins::for_local_folding();
        let mut caller = body(1, 1, false);
        caller.strings.push("occupied".into());
        let mut copied = HashMap::default();
        let mut hashes = Vec::new();
        for text in ["first", "second", "first"] {
            let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fact);
            let value = b.const_str(text);
            let record = b.refs_record(&[value; 64]);
            let row = b.emit(Tag::NewStruct, NONE, record, Ty::I32, NodeIdx::NONE);
            let source = b.finish(row, &[]).expect("literal record");
            let origin = origins
                .literal(
                    &pool,
                    &|_| Hash128(1),
                    &source,
                    row.0 as usize,
                    &mut HashMap::default(),
                )
                .expect("constant fields");
            hashes.push(origins.signature(&[origin]));
            let list = origins.items(&[origin]);
            let fact = origins.parts(vec![list]);
            for &field in origins.literal_fields(fact, 0, Ty::I32).expect("fields") {
                let (_, slot) = origins.copy_field(field, &mut caller, &mut copied);
                assert_eq!(
                    &*caller.strings[usize::try_from(slot).expect("string index")],
                    text
                );
            }
        }
        assert_eq!(origins.strings.len(), 3);
        assert_eq!(caller.strings.len(), 4);
        assert_eq!(&*caller.strings[0], "occupied");
        assert_ne!(hashes[0], hashes[1]);
        assert_eq!(hashes[0], hashes[2]);
    }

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
        let mut last = b.get(p, hd_tir::ir::ReadMode::Copy, Ty::I32, syn);
        for _ in 0..width {
            let mut value = b.get(p, hd_tir::ir::ReadMode::Copy, Ty::I32, syn);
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
                &Shapes::default(),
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
            &Shapes::default(),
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
            &Shapes {
                items: Some(Ty::I32),
                ..Shapes::default()
            },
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
        let mut value = b.get(p, hd_tir::ir::ReadMode::Copy, node, NodeIdx::NONE);
        let facts = b.field(value, 0, hd_tir::ir::ReadMode::Copy, Ty::I32, NodeIdx::NONE);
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
            &Shapes {
                facts: Some(Ty::I32),
                ..Shapes::default()
            },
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

    /// A fact list built in place, `l := start(0)`, then `push(&mut l, a)`
    /// and `push(&mut l, b)`, read as the body's value: the list of `a`'s
    /// and `b`'s origins, in order. Another `&mut l` that is no push's
    /// receiver leaves the list unknown.
    #[test]
    fn pushes_onto_a_started_list_build_its_items_in_order() {
        for escapes in [false, true] {
            let pool = InternPool::default();
            let reference = pool.reference(Ty::I32, true, false);
            let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
            let syn = NodeIdx::NONE;
            let params =
                [0, 1].map(|k| b.local(Ty::I32, Symbol::from_raw(k), local_flags::PARAM, syn));
            let list = b.local(Ty::I32, Symbol::from_raw(2), 0, syn);
            let block = b.open_block();
            let capacity = b.const_value(Ty::I32, 2);
            let start = builder_call(&mut b, START, &[capacity], Ty::I32);
            b.set(list, start, syn);
            let at = b.place(&Place::local(list));
            for p in params {
                let receiver = b.emit(Tag::Ref, at, ref_word::MUT, reference, syn);
                let item = b.get(p, hd_tir::ir::ReadMode::Copy, Ty::I32, syn);
                builder_call(&mut b, PUSH, &[receiver, item], Ty::VOID);
            }
            if escapes {
                let other = b.emit(Tag::Ref, at, ref_word::MUT, reference, syn);
                builder_call(&mut b, DefId::from_raw(902), &[other], Ty::VOID);
            }
            let value = b.get(list, hd_tir::ir::ReadMode::Copy, Ty::I32, syn);
            let root = b.close_block(block, Some(value), Ty::I32, syn);
            let body = b.finish(root, &[]).expect("built list TIR");
            let mut origins = Origins::default();
            let known =
                [Ty::I32, Ty::BOOL].map(|t| origins.dynamic(&|t| Hash128(u128::from(t.0)), t));
            assert_ne!(known[0], known[1]);
            let values = origins.analyze(
                &pool,
                &Shapes {
                    items: Some(Ty::I32),
                    builder: Some(builder()),
                    ..Shapes::default()
                },
                &|t| Hash128(u128::from(t.0)),
                &body,
                &known,
                &HashMap::default(),
            );
            let built = values[body.sub_root[0] as usize];
            if escapes {
                assert_eq!(origins.items_empty(built), None);
            } else {
                assert_eq!(origins.items_empty(built), Some(false));
                assert_eq!([0, 1].map(|k| origins.field(built, k)), known);
            }
        }
    }

    /// An optimized body inlined the start: the list's one store is the
    /// copy's wrapper, whose value is the call the start forwards to.
    /// Named in [`Builder::forwards`], it starts the list as the start
    /// does; any other call leaves the list unknown.
    #[test]
    fn an_inlined_start_starts_the_list_through_the_call_it_forwards_to() {
        use hd_tir::ir::Providers;
        const FORWARD: DefId = DefId::from_raw(903);
        for forwards in [false, true] {
            let pool = InternPool::default();
            let reference = pool.reference(Ty::I32, true, false);
            let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
            let syn = NodeIdx::NONE;
            let param = b.local(Ty::I32, Symbol::from_raw(0), local_flags::PARAM, syn);
            let list = b.local(Ty::I32, Symbol::from_raw(1), 0, syn);
            let block = b.open_block();
            let label = b.open_loop();
            let inner = b.open_block();
            let capacity = b.const_value(Ty::I32, 1);
            let callee = Callee::Item {
                def: FORWARD,
                targs: TyList::EMPTY,
            };
            let start = b.call(&callee, &[capacity], Providers::None, Ty::I32, syn);
            b.emit(Tag::Break, label.0.raw(), start.0, Ty::NEVER, syn);
            let inner = b.close_block(inner, None, Ty::I32, syn);
            b.body_mut().label_inst[label.0.idx()] = inner.0;
            let scope = b.open_scope();
            let copy = b.close_scope(scope, inner, Ty::I32, syn);
            b.set(list, copy, syn);
            let at = b.place(&Place::local(list));
            let receiver = b.emit(Tag::Ref, at, ref_word::MUT, reference, syn);
            let item = b.get(param, hd_tir::ir::ReadMode::Copy, Ty::I32, syn);
            builder_call(&mut b, PUSH, &[receiver, item], Ty::VOID);
            let value = b.get(list, hd_tir::ir::ReadMode::Copy, Ty::I32, syn);
            let root = b.close_block(block, Some(value), Ty::I32, syn);
            let body = b.finish(root, &[]).expect("inlined start TIR");
            let mut origins = Origins::default();
            let known = origins.dynamic(&|t| Hash128(u128::from(t.0)), Ty::I32);
            let builder = Builder {
                forwards: if forwards {
                    std::sync::Arc::new([(FORWARD, TyList::EMPTY)])
                } else {
                    std::sync::Arc::new([])
                },
                ..builder()
            };
            let shapes = Shapes {
                items: Some(Ty::I32),
                builder: Some(builder),
                ..Shapes::default()
            };
            assert_eq!(starts_fact_list(&body, &shapes), forwards);
            let values = origins.analyze(
                &pool,
                &shapes,
                &|t| Hash128(u128::from(t.0)),
                &body,
                &[known],
                &HashMap::default(),
            );
            let built = values[body.sub_root[0] as usize];
            if forwards {
                assert_eq!(origins.items_empty(built), Some(false));
                assert_eq!(origins.field(built, 0), known);
            } else {
                assert_eq!(origins.items_empty(built), None);
            }
        }
    }

    struct Graph {
        pool: InternPool,
        depth: u32,
        cyclic: bool,
        visits: std::cell::Cell<u32>,
    }

    /// The list protocol of the tests' fact lists, of type `i32`.
    const START: DefId = DefId::from_raw(900);
    const PUSH: DefId = DefId::from_raw(901);

    fn builder() -> Builder {
        Builder {
            start: START,
            push: PUSH,
            forwards: std::sync::Arc::new([]),
        }
    }

    /// A call of `method`, a `builder()` method, of `args`.
    fn builder_call(b: &mut TirBuilder, method: DefId, args: &[Ref], ty: Ty) -> Ref {
        use hd_tir::ir::{Callee, ChoiceKind, Providers};
        let callee = Callee::TraitMethod {
            trait_: DefId::from_raw(899),
            method,
            self_ty: Ty::I32,
            targs: TyList::EMPTY,
            choice: (ChoiceKind::Bound, 0),
        };
        b.call(&callee, args, Providers::None, ty, NodeIdx::NONE)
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
                let capacity = b.const_value(Ty::I32, 0);
                builder_call(&mut b, START, &[capacity], Ty::I32)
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
        fn fact_builder(&self) -> Option<Builder> {
            Some(builder())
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
