//! LLVM `GlobalOpt` evaluates initializers before `ConstantFoldLoadFromConstPtr`
//! consults them. Here the ordinary inliner exposes the constructor and the
//! existing static-data resolver proves each load. Only the analysis copy is
//! changed. Its new row indices and original execution effects stay separate.
//!
//! The online SCC walk enters each requested initializer once per caller,
//! including when a thousand reads share it. Completed indices are shared
//! across callers. Replay only direct dependency records at each visited node,
//! never the transitive suffix at every depth. Work is linear in reached
//! initializers, their direct edges, reads and the ordinary inliner work.
//! Concurrent misses may race, as in the callee memo. No lock spans a query.

use super::{CopyReads, OptEnv, inline_raw, lock};
use crate::static_data::{Source, Statics, stored_globals};
use hd_base::{
    DefId, Hash128, HashMap, StableHasher,
    scc::{Event, Online},
};
use hd_tir::ir::{Body, Tag, place};
use hd_types::TyList;
use std::{
    cell::RefCell,
    sync::{Arc, Mutex},
};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Key {
    Call(DefId, TyList),
    Module(DefId),
}

#[derive(Clone, Copy)]
struct Use {
    key: Key,
    binding: Option<DefId>,
}

struct Prepared {
    source: Source,
    stores: HashMap<DefId, u32>,
}

struct Answer {
    edges: Vec<Use>,
    reads: [CopyReads; 2],
    value: Option<Prepared>,
}

#[derive(Default)]
pub(super) struct Cache(Mutex<HashMap<Key, Arc<Answer>>>);

type Originals = HashMap<DefId, (Arc<Body>, Hash128)>;

fn operation(env: &dyn OptEnv, def: DefId) -> crate::static_data::Operation {
    use crate::static_data::Operation;
    match env.intrinsic(def).as_deref() {
        Some("ptr_offset") => Operation::Offset,
        Some("ptr_ref") => Operation::Borrow,
        Some("ptr_size_of" | "ptr_align_of") => Operation::Layout,
        None if env.fresh_allocator(def) => Operation::Allocate,
        _ => Operation::Unknown,
    }
}

// Reuse the same projection and forwarding rules as the eventual lookup.
// The callbacks see only references actually reached by a read. Module
// constants share one initializer even when their binding names differ.
fn inputs(env: &dyn OptEnv, body: &Body, originals: &mut Originals) -> Vec<Use> {
    let mut loads = (0..body.len())
        .filter(|&i| body.tags[i] == Tag::Read && body.data[i][0] & place::BARE_LOCAL == 0)
        .peekable();
    let readers = super::readers::sites(env, body);
    if loads.peek().is_none() && readers.is_empty() {
        return Vec::new();
    }
    let edges = RefCell::new(Vec::new());
    let raw = RefCell::new(originals);
    let once = |def, args| {
        edges.borrow_mut().push(Use {
            key: Key::Call(def, args),
            binding: None,
        });
        None
    };
    let global = |def| {
        let c = env.constant_global(def)?;
        let init = c.body.item;
        raw.borrow_mut().entry(init).or_insert((c.body, c.hash));
        edges.borrow_mut().push(Use {
            key: Key::Module(init),
            binding: Some(def),
        });
        None
    };
    let op = |def| operation(env, def);
    let mut index = Statics::for_loads(env.pool(), &once, &global, body, Some(&op));
    for (c, r) in readers {
        r.discover(body, c, &mut index);
    }
    for i in loads {
        if let Some(p) = body.decode_place(body.data[i][0]) {
            let _ = index.leaf(body, &p);
        }
    }
    edges.into_inner()
}

fn populate(statics: &mut Statics<'_>, edges: &[Use], cache: &Cache) {
    for edge in edges {
        let Some(answer) = lock(&cache.0).get(&edge.key).cloned() else {
            continue;
        };
        let Some(p) = &answer.value else { continue };
        match edge.key {
            Key::Module(_) => {
                if let Some(def) = edge.binding
                    && let Some(&value) = p.stores.get(&def)
                {
                    statics.supply(def, TyList::EMPTY, &p.source, Some(value));
                }
            }
            Key::Call(def, args) => statics.supply(def, args, &p.source, None),
        }
    }
}

fn apply(
    env: &dyn OptEnv,
    body: &mut Body,
    hash: Hash128,
    edges: &[Use],
    cache: &Cache,
) -> Hash128 {
    let op = |def| operation(env, def);
    let mut statics = Statics::for_loads(env.pool(), &|_, _| None, &|_| None, body, Some(&op));
    populate(&mut statics, edges, cache);
    if statics.sources.is_empty() {
        return hash;
    }
    finish(env, body, hash, statics)
}

fn finish(env: &dyn OptEnv, body: &mut Body, hash: Hash128, statics: Statics<'_>) -> Hash128 {
    let used = env.fold_from(body, statics);
    if used.is_empty() {
        return hash;
    }
    let mut h = StableHasher::new("post-inline-initializers-v1");
    h.hash(hash);
    for part in used {
        h.hash(part);
    }
    h.finish()
}

// Retaining a call for size or a Memory result is an emission policy.
// As in LLVM's evaluator, inspect its definition in private storage only.
// One ordinary inline pass precedes this walk. Each remaining round may
// spend one input body's volume on small definitions, across all sites;
// no new budget is issued for rows added by a previous round.
fn expand(env: &dyn OptEnv, body: &mut Body, hash: Hash128) -> Option<Hash128> {
    let mut digest = StableHasher::new("initializer-definitions-v1");
    digest.hash(hash);
    let mut changed = false;
    let budget = body
        .len()
        .saturating_add(body.extra.len())
        .saturating_add(body.local_ty.len());
    rounds(budget, |remaining| {
        let mut sites = Vec::new();
        let loans = hd_tir::inline::loan_sites(body);
        for call in (0..body.len()).rev() {
            if body.tags[call] != Tag::Call || body.call_lends(call) != 0 {
                continue;
            }
            let Some(callee) = body.callee(call) else {
                continue;
            };
            let (def, args) = if let super::Callee::Item { def, targs } = callee {
                (def, targs)
            } else if let Some(target) = env.impl_target(&callee) {
                target
            } else {
                continue;
            };
            if def == body.item
                || env.suspends(def)
                || env.frees(def)
                || env.fresh_allocator(def)
                || env.intrinsic(def).is_some()
            {
                continue;
            }
            // Even an explicitly hinted definition must fit before we
            // instantiate it. The specialized copy is priced again below.
            let Some((raw, _)) = env.checked_body(def) else {
                continue;
            };
            if super::bounded_inline_metadata(raw).is_none() {
                continue;
            }
            let key = super::Key::new(def, args, false, false);
            let Some((mut copy, part, _)) = env.instance(key) else {
                continue;
            };
            let Some(cost) = super::bounded_inline_metadata(&copy) else {
                continue;
            };
            if !hd_tir::inline::copyable(&copy) || !env.bind_call(body, call, &mut copy, false) {
                continue;
            }
            if remaining.spend(cost).is_none() {
                continue;
            }
            let places = env.place_refs(body, call, &copy, &loans);
            digest.hash(part);
            sites.push(super::Site {
                call,
                copy,
                places,
                by_ref: places,
                by_value: 0,
                callee: false,
            });
        }
        if sites.is_empty()
            || !hd_tir::inline::inline_calls(body, sites)
                .ok()?
                .contains(&true)
        {
            return Some(false);
        }
        super::rechoose_closed(env, body);
        changed = true;
        Some(true)
    })?;
    if changed {
        env.clean_copy(body);
        Some(digest.finish())
    } else {
        Some(hash)
    }
}

struct Budget(usize);

impl Budget {
    fn spend(&mut self, cost: usize) -> Option<()> {
        self.0 = self.0.checked_sub(cost)?;
        Some(())
    }
}

fn rounds(budget: usize, mut round: impl FnMut(&mut Budget) -> Option<bool>) -> Option<()> {
    for _ in 1..super::MAX_ROUNDS {
        let mut remaining = Budget(budget);
        if !round(&mut remaining)? {
            break;
        }
    }
    Some(())
}

struct Pending {
    body: Body,
    hash: Hash128,
    edges: Vec<Use>,
    reads: CopyReads,
}

/// Recheck immutable loads when a bounded expansion exposes new literal indices.
pub fn fold(env: &dyn OptEnv, body: &mut Body, hash: Hash128) -> Hash128 {
    let Some(memo) = env.memo().filter(|_| env.const_fold()) else {
        return hash;
    };
    let cache = &memo.initializers;
    let mut originals = Originals::default();
    let roots = inputs(env, body, &mut originals);
    if roots.is_empty() {
        return hash;
    }
    cache.ensure(
        &roots,
        |key| {
            env.reads_open();
            let raw = match key {
                Key::Call(def, args) => env.once_body(def, args).map(|(b, h)| (b, h, args)),
                Key::Module(def) => originals
                    .get(&def)
                    .map(|(b, h)| (b.clone(), *h, TyList::EMPTY)),
            };
            let work = raw.and_then(|(raw, hash, args)| {
                let mut copy = (*raw).clone();
                super::rechoose_closed(env, &mut copy);
                let hash = inline_raw(env, &mut copy, args, hash);
                let hash = expand(env, &mut copy, hash)?;
                let edges = inputs(env, &copy, &mut originals);
                Some((copy, hash, edges))
            });
            let reads = env.reads_close();
            env.reads_note(&reads);
            work.map(|(body, hash, edges)| Pending {
                body,
                hash,
                edges,
                reads,
            })
        },
        |key, mut job| {
            env.reads_open();
            let after = apply(env, &mut job.body, job.hash, &job.edges, cache);
            let value = env.simplify(&mut job.body, true, after).map(|h| {
                let module = matches!(key, Key::Module(_));
                let stores = if module {
                    stored_globals(&job.body)
                } else {
                    HashMap::default()
                };
                let source =
                    Source::evaluate(env.pool(), job.body, h, module, &|def| operation(env, def));
                Prepared { source, stores }
            });
            let reads = env.reads_close();
            env.reads_note(&reads);
            Answer {
                edges: job.edges,
                reads: [job.reads, reads],
                value,
            }
        },
        |reads| env.reads_note(reads),
    );
    let hash = apply(env, body, hash, &roots, cache);
    let sites = super::readers::sites(env, body);
    if sites.is_empty() {
        return hash;
    }
    let op = |def| operation(env, def);
    let mut statics = Statics::for_loads(env.pool(), &|_, _| None, &|_| None, body, Some(&op));
    populate(&mut statics, &roots, cache);
    let after = super::readers::inline(env, body, hash, statics, &op, sites);
    if after == hash {
        return hash;
    }
    // An inlined return may leave an unreachable implicit exit after
    // a break. Sweep it before counting the incoming constructor values.
    if let Some(clean) = hd_mono::defaults::fold(body, &|_| None, true, env.pool().target()) {
        *body = clean;
    }
    // One cleanup of the new calls' results. Keep the original operands
    // and loan boundaries, using the chosen payload only for static loads.
    let mut index = Statics::for_loads(env.pool(), &|_, _| None, &|_| None, body, Some(&op));
    populate(&mut index, &roots, cache);
    let mut bindings = Vec::new();
    let projections =
        crate::known_variant::projections(body, &|c| env.call_may_write(c), |b, dominates| {
            bindings = index.shared_bindings(b, dominates);
        });
    let after = forward_bindings(body, &bindings, after);
    if projections.is_empty() {
        return after;
    }
    index.projections = projections;
    finish(env, body, after, index)
}

fn forward_bindings(b: &mut Body, bindings: &[Option<(u32, Hash128)>], hash: Hash128) -> Hash128 {
    use hd_tir::ir::{NONE, PlaceRoot, Ref, Root, u32_of};
    if !bindings.iter().any(Option::is_some) {
        return hash;
    }
    let mut digest = StableHasher::new("shared-binding-v1");
    digest.hash(hash);
    let empty = b.push_record(&[]);
    for i in 0..b.len() {
        if !matches!(b.tags[i], Tag::Read | Tag::Ref | Tag::Store) {
            continue;
        }
        let place = b.data[i][0];
        let Root::Local(l) = b.view(place).root else {
            continue;
        };
        let Some((value, source)) = bindings[l as usize] else {
            continue;
        };
        if b.tags[i] == Tag::Store {
            b.tags[i] = Tag::Block;
            b.data[i] = [empty, NONE];
            b.ty[i] = hd_types::Ty::VOID;
        } else {
            let Some(mut p) = b.decode_place(place) else {
                continue;
            };
            p.root = PlaceRoot::Value(Ref(value));
            if let Some(words) = p.words() {
                b.data[i][0] = b.push_record(&words);
            }
        }
        digest.u32(u32_of(i));
        digest.hash(source);
    }
    digest.finish()
}

impl Cache {
    fn ensure(
        &self,
        roots: &[Use],
        mut enter: impl FnMut(Key) -> Option<Pending>,
        mut finish: impl FnMut(Key, Pending) -> Answer,
        mut replay: impl FnMut(&CopyReads),
    ) {
        let mut pending = HashMap::default();
        let mut walk = Online::default();
        for root in roots {
            walk.visit(root.key, |event| {
                match event {
                    Event::Enter(key, out) => {
                        let ready = lock(&self.0).get(&key).cloned();
                        if let Some(a) = ready {
                            for read in &a.reads {
                                replay(read);
                            }
                            out.extend(a.edges.iter().map(|e| e.key));
                        } else if let Some(job) = enter(key) {
                            out.extend(job.edges.iter().map(|e| e.key));
                            pending.insert(key, job);
                        }
                    }
                    Event::Component(nodes, cyclic) => {
                        for &key in nodes {
                            let Some(job) = pending.remove(&key) else {
                                continue;
                            };
                            // Cache a refusal too. Retain the direct edges so
                            // subsequent callers replay all dependencies of
                            // the cycle without re-inlining any of its nodes.
                            let answer = if cyclic {
                                Answer {
                                    edges: job.edges,
                                    reads: [job.reads, None],
                                    value: None,
                                }
                            } else {
                                finish(key, job)
                            };
                            lock(&self.0).entry(key).or_insert_with(|| Arc::new(answer));
                        }
                    }
                    Event::Edge(..) | Event::Finish(..) => {}
                }
                true
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hd_tir::ir::BodyKind;
    #[test]
    fn expansion_limits_total_volume_and_stops_on_failure() {
        let width = 1_000;
        let mut visits = 0;
        let mut copied = 0;
        rounds(width, |budget| {
            for _ in 0..width {
                visits += 1;
                if budget.spend(3).is_some() {
                    copied += 3;
                }
            }
            Some(true)
        })
        .unwrap();
        assert_eq!(visits, width * 3);
        assert_eq!(copied, (width / 3) * 3 * 3);
        for stop in [None, Some(false)] {
            let mut count = 0;
            let result = rounds(width, |_| {
                count += 1;
                stop
            });
            assert_eq!(result, stop.map(|_| ()));
            assert_eq!(count, 1);
        }
    }

    fn edge(id: u32) -> Use {
        Use {
            key: Key::Call(DefId::from_raw(id), TyList::EMPTY),
            binding: None,
        }
    }
    fn pending(key: Key, edges: Vec<Use>) -> Pending {
        let Key::Call(def, _) = key else {
            unreachable!("ruled out: edge creates only call keys")
        };
        Pending {
            body: Body::new(def, BodyKind::Handle),
            hash: Hash128::default(),
            edges,
            reads: None,
        }
    }
    #[test]
    fn shared_initializers_are_prepared_once_and_replayed_by_edge() {
        for (width, depth) in [(1, 1), (1000, 20), (1, 8192)] {
            let cache = Cache::default();
            let mut enters = 0;
            let mut finishes = 0;
            let mut replays = 0;
            let roots = vec![edge(1); width];
            for _ in 0..2 {
                cache.ensure(
                    &roots,
                    |key| {
                        enters += 1;
                        let mut job = pending(key, Vec::new());
                        let i = job.body.item.raw();
                        if i < depth {
                            job.edges.push(edge(i + 1));
                        }
                        Some(job)
                    },
                    |_, job| {
                        finishes += 1;
                        assert_eq!(job.body.item.raw(), depth + 1 - finishes);
                        Answer {
                            edges: job.edges,
                            reads: [None, None],
                            value: None,
                        }
                    },
                    |_| replays += 1,
                );
            }
            assert_eq!((enters, finishes, replays), (depth, depth, 2 * depth));
        }
    }
    #[test]
    fn a_cycle_never_publishes_a_partial_initializer() {
        let cache = Cache::default();
        cache.ensure(
            &[edge(1)],
            |key| {
                Some(pending(
                    key,
                    vec![if key == edge(1).key { edge(2) } else { edge(1) }],
                ))
            },
            |_, _| panic!("cyclic initializer evaluated"),
            |_| panic!("fresh cache"),
        );
        let mut replays = 0;
        cache.ensure(
            &[edge(2), edge(1)],
            |_| panic!("cyclic initializer prepared twice"),
            |_, _| panic!("cyclic initializer evaluated"),
            |_| replays += 1,
        );
        assert_eq!(replays, 4);
        let answers = lock(&cache.0);
        assert_eq!(answers.len(), 2);
        assert!(answers.values().all(|a| a.value.is_none()));
    }
}
