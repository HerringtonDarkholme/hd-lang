//! Instance/layout facts for the link-time TIR pointer-loan analysis.
//! This adapter never reads the emitter's loan-answer tables.

use hd_base::{DefId, HashMap, InstId};
use hd_mono::{Sub, Target, TargetKind};
use hd_tir::ir::{Body, Proj, Tag};
use hd_tir::own::pointer::{self, Call, Context, Conversion, Reference};
use hd_types::{Ty, TyList};
use std::sync::Arc;

use super::{borrow, excl};
use crate::Input;
use crate::layout::{self, Kind};
use crate::module::{self, Module};

mod store;

struct Facts<'a, 'b, 's> {
    input: &'a Input<'b>,
    /// The module's prepared facts, which the threads read.
    module: &'a module::Facts,
    /// The layout cache the mapping threads keep for this link
    /// ([`hd_layout::cached_for_run`]).
    layouts: u64,
    /// Each instance's body, by instance number, which every fact reads.
    bodies: Vec<Option<&'a Body>>,
    rows: Vec<Arc<[usize]>>,
    /// The store each instance's facts come from while unchanged.
    store: Option<&'s store::Store<'a, 's, 'b>>,
}

/// The link's pointer-loan decisions; with `bases`, each instance's facts
/// from the store while unchanged ([`store`]).
pub(super) fn decide<'a>(
    input: &Input<'a>,
    module: &Module,
    layouts: u64,
    bases: Option<&crate::units::Bases<'_, 'a>>,
) -> hd_base::StageResult<pointer::Decisions> {
    let mut bodies = vec![None; input.collected.table.item.len()];
    // The retained body references keep these identities live throughout
    // preparation; no pointer key survives in Module. A generic body's
    // instruction groups are built once, shared by all its instances.
    // Each distinct body, numbered in first-use order, whose groups are
    // built on the link's threads.
    // Each instance keeps its body's number, so the rows below take its
    // groups with no second table probe.
    let mut at: HashMap<*const Body, usize> = HashMap::default();
    let mut distinct: Vec<&Body> = Vec::new();
    let mut number = vec![usize::MAX; input.collected.table.item.len()];
    for &id in input.order {
        let Some(b) = (input.body)(id) else {
            continue;
        };
        bodies[id.idx()] = Some(b);
        number[id.idx()] = *at.entry(std::ptr::from_ref(b)).or_insert_with(|| {
            distinct.push(b);
            distinct.len() - 1
        });
    }
    let grouped: Vec<Vec<Arc<[usize]>>> = hd_sched::par_map(&distinct, |b| {
        let mut rows = vec![Vec::new(); b.sub_root.len()];
        for (i, sub) in b.inst_subs().into_iter().enumerate() {
            rows[sub as usize].push(i);
        }
        rows.into_iter().map(Arc::from).collect()
    });
    for b in &distinct {
        crate::work::use_facts(b.len());
    }
    let mut rows: Vec<Arc<[usize]>> = vec![Arc::from([]); input.collected.table.item.len()];
    for &id in input.order {
        let (Some(_), Sub::Body(scope)) = (bodies[id.idx()], input.collected.table.sub[id.idx()])
        else {
            continue;
        };
        let groups = &grouped[number[id.idx()]];
        rows[id.idx()] = Arc::clone(&groups[usize::from(scope)]);
    }
    let store = bases.map(|bases| store::Store::new(input, module, bases));
    let facts = Facts {
        input,
        module,
        layouts,
        bodies,
        rows,
        store: store.as_ref(),
    };
    let decisions = pointer::decide(&facts);
    drop(facts);
    if let Some(store) = store {
        store.finish()?;
    }
    Ok(decisions)
}

impl Facts<'_, '_, '_> {
    fn target(&self, id: InstId, instruction: u32) -> Option<&Target> {
        self.input.collected.calls[id.idx()].get(&instruction)
    }
}

impl Context for Facts<'_, '_, '_> {
    fn order(&self) -> &[InstId] {
        self.input.order
    }

    fn body(&self, id: InstId) -> Option<&Body> {
        self.bodies[id.idx()].or_else(|| (self.input.body)(id))
    }

    fn instructions(&self, id: InstId) -> &[usize] {
        crate::work::use_facts(self.rows[id.idx()].len());
        &self.rows[id.idx()]
    }

    fn source(&self, id: InstId) -> Option<(DefId, TyList, u16)> {
        let t = &self.input.collected.table;
        match t.sub[id.idx()] {
            Sub::Body(k) => Some((t.item[id.idx()], t.args[id.idx()], k)),
            Sub::Adapter => None,
        }
    }

    fn reference(&self, ty: Ty) -> Option<Reference> {
        match layout::kind(self.input.pool, self.input.env, ty) {
            Kind::Ref { target, whole, fat } => Some(Reference {
                target,
                whole,
                fat,
                mutable: layout::ref_mutable(self.input.pool, self.input.env, ty),
            }),
            Kind::Value => None,
        }
    }

    fn strip(&self, ty: Ty) -> Ty {
        layout::strip_newtype(self.input.pool, self.input.env, ty)
    }

    fn shared_census(&self) {
        crate::work::shared_census();
    }

    fn object(&self, def: DefId) -> bool {
        let path = self.input.env.path_hash(def);
        let object = self.module.objects.contains(&path);
        store::read_object(path, object);
        object
    }

    fn type_crossings(&self, root: Ty, steps: &[Proj]) -> Vec<(usize, Ty)> {
        borrow::crossings(self.input.pool, self.input.env, root, steps)
    }

    fn call(&self, id: InstId, instruction: u32) -> Option<Call> {
        let target = self.target(id, instruction)?;
        let direct = |c: &hd_mono::CallTarget| match c.kind {
            TargetKind::Instance => vec![c.key],
            TargetKind::Intrinsic(_) | TargetKind::Builtin { .. } => Vec::new(),
        };
        let keys = match target {
            Target::Call(c)
            | Target::CrossingNumber { call: c, .. }
            | Target::Default { call: c, .. } => Some(direct(c)),
            Target::KnownClosure(k) => Some(vec![*k]),
            Target::Dyn => None,
            _ => Some(Vec::new()),
        };
        Some(Call {
            default: matches!(target, Target::Default { .. }),
            callees: keys.map(|keys| {
                keys.into_iter()
                    .map(|k| {
                        store::read_callee(k);
                        self.module.instance(k).filter(|id| {
                            matches!(self.input.collected.table.sub[id.idx()], Sub::Body(_))
                        })
                    })
                    .collect()
            }),
        })
    }

    fn receiver(&self, id: InstId, instruction: u32) -> Option<Option<bool>> {
        excl::call_info(
            self.input,
            self.body(id)?,
            instruction as usize,
            self.target(id, instruction),
        )
    }

    fn params(&self, id: InstId, instruction: u32) -> Vec<Ty> {
        let target = self.target(id, instruction);
        if let Some(Target::Call(c) | Target::CrossingNumber { call: c, .. }) = target {
            store::read_callee(c.key);
        }
        borrow::call_params(self.input, self.module, target)
    }

    fn dyn_receiver(&self, id: InstId, value: usize) -> Option<DefId> {
        let tr = borrow::dyn_receiver(self.input.pool, self.input.env, self.body(id)?, value)?;
        store::read_trait(tr);
        Some(tr)
    }

    fn instance_facts(
        &self,
        id: InstId,
        types: &HashMap<DefId, Vec<Ty>>,
        derive: &dyn Fn() -> pointer::InstanceFacts,
    ) -> pointer::InstanceFacts {
        match self.store {
            Some(store) => store.facts(id, types, derive),
            None => derive(),
        }
    }

    fn param_locals(&self, id: InstId) -> Vec<usize> {
        self.body(id).map_or_else(Vec::new, |b| {
            super::param_local_ids(b)
                .map(hd_base::LocalId::idx)
                .collect()
        })
    }

    /// On the link task's threads, each keeping this link's layouts.
    fn map<T: Sync, R: Send>(&self, items: &[T], f: impl Fn(&T) -> R + Sync + Send) -> Vec<R> {
        hd_sched::par_map(items, |item| {
            hd_layout::cached_for_run(self.layouts, || f(item))
        })
    }

    fn conversions(&self) -> Vec<Conversion> {
        let mut out = Vec::new();
        // A node's identity includes the concrete payload. Revisiting it at
        // another coercion cannot add a trait/object pair to dyn_types. Keep
        // first encounter order, but traverse each node/edge only once here.
        let mut seen = hd_base::HashSet::default();
        for &id in self.input.order {
            let Some(b) = self.body(id) else {
                continue;
            };
            for (&i, target) in &self.input.collected.calls[id.idx()] {
                let (Target::VTable(vt), Some(&Tag::Coerce)) = (target, b.tags.get(i as usize))
                else {
                    continue;
                };
                let a = b.data[i as usize][0];
                let Some(&from) = b.ty.get(a as usize) else {
                    continue;
                };
                let mut parents = Vec::new();
                let mut todo = vec![*vt];
                while let Some(id) = todo.pop() {
                    hd_mono::work::dyn_conversion(1);
                    if !seen.insert(id) {
                        continue;
                    }
                    let node = &self.input.collected.vtables[id.0];
                    parents.push(node.trait_);
                    todo.extend(node.parents.iter().rev().copied());
                }
                out.push(Conversion {
                    from,
                    traits: parents,
                });
            }
        }
        out
    }
}
