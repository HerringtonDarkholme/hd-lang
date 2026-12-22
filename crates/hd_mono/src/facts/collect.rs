//! Parameter-only function specialization, following LLVM's useful-argument
//! signatures. A candidate carries exactly one Facts parameter; aggregate
//! arguments remain unknown. Unlike LLVM's clone-count limit, admission uses
//! actual folds and a memoized reachability graph with no added language cap.

use std::sync::Arc;

use hd_base::{DefId, Hash128, HashMap, InstId, StableHasher, StageResult};
use hd_tir::ir::Body;
use hd_types::{TyData, TyList};

use super::{Context, Origin, UNKNOWN, useful};
use crate::{CallTarget, Cx, Sub, Target, TargetKind, defaults, subst};

struct Candidate {
    base: InstId,
    context: Origin,
    /// A successful direct fold; forwarders share their base's body instead.
    folded: Option<Arc<Body>>,
    reverse: Vec<usize>,
    productive: bool,
    registered: Option<Hash128>,
}

#[derive(Default)]
struct Admission {
    useful: HashMap<InstId, Vec<bool>>,
    /// A folded body can expose a new scalar/default copy of an already
    /// selected function. Its formal positions and promotion ABI are unchanged.
    signatures: HashMap<(DefId, TyList, u64), Vec<bool>>,
    direct: HashMap<(DefId, TyList), Vec<bool>>,
    calls: Vec<HashMap<u32, Target>>,
    bodies: HashMap<InstId, Arc<Body>>,
    keys: HashMap<(InstId, Origin), usize>,
    nodes: Vec<Candidate>,
    next: usize,
    positive: Vec<usize>,
}

impl Admission {
    fn candidate(&mut self, base: InstId, context: Origin) -> usize {
        *self.keys.entry((base, context)).or_insert_with(|| {
            crate::work::fact_work(|work| work.candidates += 1);
            let id = self.nodes.len();
            self.nodes.push(Candidate {
                base,
                context,
                folded: None,
                reverse: Vec::new(),
                productive: false,
                registered: None,
            });
            id
        })
    }

    fn mark(&mut self, id: usize) {
        if !self.nodes[id].productive {
            self.nodes[id].productive = true;
            self.positive.push(id);
        }
    }

    fn reaches(&mut self, parent: usize, child: usize) {
        crate::work::fact_work(|work| work.candidate_edges += 1);
        if self.nodes[child].productive {
            self.mark(parent);
        } else {
            self.nodes[child].reverse.push(parent);
        }
    }

    /// cost: each candidate changes false→true once and every reverse edge is
    /// visited once. Forwarding cycles without a direct fold stay unregistered.
    fn mark_productive(&mut self) {
        while let Some(id) = self.positive.pop() {
            for parent in std::mem::take(&mut self.nodes[id].reverse) {
                crate::work::fact_work(|work| work.productivity_edges += 1);
                self.mark(parent);
            }
        }
    }
}

impl Cx<'_> {
    /// Ordinary selection completes first, so usefulness reads actual mono
    /// targets, including chosen impls/defaults/closures, rather than a second
    /// approximate front-end call graph.
    pub(crate) fn specialize_facts(&mut self, next: &mut usize) -> StageResult<()> {
        if self.env.fact_proof_env().is_none() {
            return Ok(());
        }
        let selected: Vec<_> = (0..self.out.table.len())
            .filter_map(|i| {
                let id = InstId::from_raw(hd_tir::ir::u32_of(i));
                let Sub::Body(sub) = self.out.table.sub[i] else {
                    return None;
                };
                Some(useful::SelectedBody {
                    id,
                    body: self.fact_selected(id)?,
                    sub: u32::from(sub),
                })
            })
            .collect();
        let flags = useful::analyze(&selected, &self.out.calls, &self.target_ids, |d| {
            self.env.is_fact_find(d)
        });
        if flags.is_empty() {
            return Ok(());
        }
        let mut admission = Admission {
            useful: flags,
            calls: self.out.calls.clone(),
            ..Admission::default()
        };
        // Stable table order, never hash-map order, determines candidate keys
        // and the first productive argument selected at each incoming call.
        for i in 0..self.out.table.len() {
            let id = InstId::from_raw(hd_tir::ir::u32_of(i));
            if self.out.table.sub[i] == Sub::Body(0)
                && let Some(flags) = admission.useful.get(&id)
            {
                let signature = (
                    self.out.table.item[i],
                    self.out.table.args[i],
                    defaults::promoted_mask(&self.out.table.defaults[i]),
                );
                let mask = admission.signatures.entry(signature).or_default();
                mask.resize(mask.len().max(flags.len()), false);
                for (slot, &used) in mask.iter_mut().zip(flags) {
                    *slot |= used;
                }
            }
        }
        let mut first = 0;
        loop {
            let end = self.out.table.len();
            // cost: each selected instance is considered once. Only a body
            // calling a useful direct-Facts formal needs the origin proof.
            for i in first..end {
                self.retarget_facts(InstId::from_raw(hd_tir::ir::u32_of(i)), &mut admission)?;
            }
            self.drain(next)?;
            if self.out.table.len() == end {
                break;
            }
            first = end;
            // Snapshot only newly selected instances, before their call maps
            // are retargeted. A candidate always refers to this ordinary ABI.
            admission.calls.extend_from_slice(&self.out.calls[end..]);
        }
        Ok(())
    }

    fn fact_selected(&self, id: InstId) -> Option<&Body> {
        let i = id.idx();
        self.out
            .instance_bodies
            .get(&id)
            .map(AsRef::as_ref)
            .or_else(|| {
                let item = self.out.table.item[i];
                let args = self.out.table.args[i];
                let supplied = self
                    .pool
                    .list_items(args)
                    .first()
                    .copied()
                    .or_else(|| (args == TyList::EMPTY).then_some(hd_types::Ty::VOID));
                supplied
                    .and_then(|ty| self.out.supplied.get(&(item, ty)))
                    .map(AsRef::as_ref)
                    .or_else(|| self.env.body(item))
            })
    }

    fn fact_shared(&mut self, id: InstId, admission: &mut Admission) -> Option<Arc<Body>> {
        if let Some(body) = admission.bodies.get(&id) {
            return Some(body.clone());
        }
        let body = self
            .out
            .instance_bodies
            .get(&id)
            .cloned()
            .or_else(|| self.fact_selected(id).map(|body| Arc::new(body.clone())))?;
        admission.bodies.insert(id, body.clone());
        Some(body)
    }

    fn fact_mask(&self, base: InstId, admission: &mut Admission) -> Vec<bool> {
        let i = base.idx();
        if self.out.table.sub[i] != Sub::Body(0) {
            return Vec::new();
        }
        let (item, args) = (self.out.table.item[i], self.out.table.args[i]);
        let Some(facts_ty) = self
            .env
            .fact_proof_env()
            .and_then(super::SourceEnv::fact_value_type)
        else {
            return Vec::new();
        };
        let proof = self.env.fact_proof_env();
        let declared = admission.direct.entry((item, args)).or_insert_with(|| {
            self.env.params(item).unwrap_or_default().iter().map(|&ty| {
                let ty = subst(self.pool, self.env, item, args, ty);
                ty == facts_ty
                    || matches!(self.pool.get(ty), TyData::Ref { inner, mutable: false, counted: false } if inner == facts_ty)
                    // A member or variant handle carries its facts behind
                    // one static record (#3337).
                    || proof.is_some_and(|env| env.fact_handle_type(ty))
            }).collect()
        });
        let flags = admission.useful.get(&base).or_else(|| {
            admission.signatures.get(&(
                item,
                args,
                defaults::promoted_mask(&self.out.table.defaults[i]),
            ))
        });
        declared
            .iter()
            .enumerate()
            .map(|(p, &direct)| direct && flags.and_then(|flags| flags.get(p)) == Some(&true))
            .collect()
    }

    fn fact_options(
        &mut self,
        body: &Body,
        at: usize,
        values: &[Origin],
        target: &CallTarget,
        admission: &mut Admission,
    ) -> Vec<usize> {
        if values.is_empty() || target.kind != TargetKind::Instance {
            return Vec::new();
        }
        let Some(&base) = self.target_ids.get(&target.key) else {
            return Vec::new();
        };
        let mask = self.fact_mask(base, admission);
        let promoted = defaults::promoted_mask(&self.out.table.defaults[base.idx()]);
        let args = body.call_args(at);
        let mut options = Vec::new();
        for (p, &used) in mask.iter().enumerate() {
            if !used {
                continue;
            }
            let mut origin = args
                .get(p)
                .and_then(|&v| values.get(v as usize))
                .copied()
                .unwrap_or(UNKNOWN);
            if promoted & (1 << p) != 0 {
                origin = self.fact_origins.dereference(origin);
            }
            if !self.fact_origins.contains_facts(origin) {
                continue;
            }
            // Exactly one formal per key. In particular, independent recursive
            // arguments never form a cartesian product of context signatures.
            let mut params = vec![UNKNOWN; p + 1];
            params[p] = origin;
            let context = self.fact_origins.parts(params);
            options.push(admission.candidate(base, context));
        }
        options
    }

    fn plan_fact_candidates(&mut self, admission: &mut Admission) -> StageResult<()> {
        // cost: each (ordinary base, one formal, shape) is memoized BEFORE its
        // body proof/ownership. Each attempted body costs O(rows + operand and
        // projection words), as generic monomorphization does per type instance.
        while admission.next < admission.nodes.len() {
            let id = admission.next;
            admission.next += 1;
            let (base, context) = (admission.nodes[id].base, admission.nodes[id].context);
            let (item, args) = (
                self.out.table.item[base.idx()],
                self.out.table.args[base.idx()],
            );
            let Some(original) = self.fact_shared(base, admission) else {
                continue;
            };
            crate::work::fact_work(|work| work.candidate_rows += original.len() as u64);
            let params = self.fact_origins.fields(context).to_vec();
            let defaults = self.out.table.defaults[base.idx()].clone();
            let folded = if self.env.is_fact_find(item) {
                let proof = self.pool.list_items(args).last().copied().and_then(|want| {
                    let env = self.env.fact_proof_env()?;
                    let want = self
                        .fact_origins
                        .type_identity(&|ty| env.fact_type_hash(ty), want);
                    self.fact_origins
                        .find(params.first().copied().unwrap_or(UNKNOWN), want)
                });
                match proof {
                    Some(slot) => self.env.fact_find_body(
                        item,
                        args,
                        slot,
                        defaults::promoted_mask(&defaults),
                    )?,
                    None => None,
                }
            } else {
                self.env.fact_context_body(
                    item,
                    args,
                    &original,
                    &mut Context {
                        defaults: &defaults,
                        params: &params,
                        origins: &mut self.fact_origins,
                        sources: &mut self.fact_sources,
                    },
                )?
            };
            if let Some(super::Folded { body, concrete }) = folded {
                if !concrete.is_empty() {
                    self.fact_proof(&body, context, Some(body.clone()), &concrete);
                }
                admission.nodes[id].folded = Some(body);
                admission.mark(id);
                continue;
            }
            let values = self.fact_proof(&original, context, Some(original.clone()), &[]);
            let calls = admission.calls.get(base.idx()).cloned().unwrap_or_default();
            for row in 0..original.len() {
                if let Some(Target::Call(target)) = calls.get(&hd_tir::ir::u32_of(row)) {
                    for child in self.fact_options(&original, row, &values, target, admission) {
                        admission.reaches(id, child);
                    }
                }
            }
        }
        admission.mark_productive();
        Ok(())
    }

    fn register_fact_candidate(
        &mut self,
        id: usize,
        admission: &mut Admission,
    ) -> StageResult<Hash128> {
        if let Some(key) = admission.nodes[id].registered {
            return Ok(key);
        }
        let (base, context) = (admission.nodes[id].base, admission.nodes[id].context);
        let (item, args) = (
            self.out.table.item[base.idx()],
            self.out.table.args[base.idx()],
        );
        let hash = self
            .fact_origins
            .signature(self.fact_origins.fields(context))
            .0;
        let mut marks = self.out.table.defaults[base.idx()].to_vec();
        #[allow(clippy::cast_possible_truncation)]
        let low = hash as u64;
        marks.extend([
            (u32::MAX - 2, defaults::Value::Scalar(low)),
            (u32::MAX - 3, defaults::Value::Scalar((hash >> 64) as u64)),
        ]);
        let known = self.out.table.known[base.idx()].clone();
        // Metadata does not add a generic-instantiation chain: the ordinary
        // base already passed the type-depth/chain checks at this signature.
        let parent = self.out.table.parent[base.idx()];
        let key = self.push_specialized(item, Sub::Body(0), args, &known, &marks, parent)?;
        crate::work::fact_work(|work| {
            work.clones += 1;
            work.forwarding_clones += u64::from(admission.nodes[id].folded.is_none());
        });
        let copy = self.target_ids[&key];
        if let Some(body) = admission.nodes[id]
            .folded
            .clone()
            .or_else(|| self.fact_shared(base, admission))
        {
            self.out.instance_bodies.insert(copy, body);
        }
        self.fact_contexts.insert(copy, context);
        admission.nodes[id].registered = Some(key);
        Ok(key)
    }

    fn retarget_facts(&mut self, id: InstId, admission: &mut Admission) -> StageResult<()> {
        let calls = self.out.calls.get(id.idx()).cloned().unwrap_or_default();
        let eligible = calls.values().any(|target| {
            let Target::Call(target) = target else {
                return false;
            };
            self.target_ids
                .get(&target.key)
                .copied()
                .is_some_and(|base| self.fact_mask(base, admission).contains(&true))
        });
        if !eligible {
            return Ok(());
        }
        let Some(body) = self.fact_shared(id, admission) else {
            return Ok(());
        };
        let values = self.fact_values(&body, id, Some(body.clone()));
        let mut reps = StableHasher::new("fact-context-retargets-v1");
        reps.hash(self.out.callee_reps[id.idx()]);
        let mut changed = false;
        for row in 0..body.len() {
            let index = hd_tir::ir::u32_of(row);
            let Some(Target::Call(target)) = calls.get(&index) else {
                continue;
            };
            let options = self.fact_options(&body, row, &values, target, admission);
            self.plan_fact_candidates(admission)?;
            let Some(chosen) = options.into_iter().find(|&c| admission.nodes[c].productive) else {
                continue;
            };
            let key = self.register_fact_candidate(chosen, admission)?;
            if key != target.key {
                let selected = CallTarget {
                    key,
                    ..target.clone()
                };
                reps.u32(index);
                self.hash_target(&selected, &mut reps);
                self.out.calls[id.idx()].insert(index, Target::Call(selected));
                changed = true;
            }
        }
        if changed {
            // Keep the original conservative dependencies, and add the exact
            // chosen targets in instruction order. No rescan of the mono graph.
            self.out.callee_reps[id.idx()] = reps.finish();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn productivity_visits_each_edge_once_and_leaves_dead_cycles_unregistered() {
        for width in [100, 1_000] {
            let depth = 20;
            let size = width * depth;
            let ((), work) = crate::work::count_fact_work(|| {
                let mut admission = Admission::default();
                let base = InstId::from_raw(0);
                for i in 0..2 * size {
                    let origin = hd_tir::ir::u32_of(i + 1);
                    assert_eq!(admission.candidate(base, origin), i);
                    assert_eq!(admission.candidate(base, origin), i);
                }
                for first in [0, size] {
                    for i in 0..size {
                        admission.reaches(first + i, first + (i + 1) % size);
                    }
                }
                admission.mark(0);
                admission.mark_productive();
                assert!(admission.nodes[..size].iter().all(|c| c.productive));
                assert!(admission.nodes[size..].iter().all(|c| !c.productive));
                assert!(admission.nodes.iter().all(|c| c.registered.is_none()));
                admission.mark_productive();
            });
            assert_eq!(work.candidates, 2 * size as u64);
            assert_eq!(work.candidate_edges, 2 * size as u64);
            assert_eq!(work.productivity_edges, size as u64);
            assert_eq!(work.clones, 0);
        }
    }
}
