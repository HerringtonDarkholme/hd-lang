//! Demand only the formal parameters that can supply a `Facts.find` receiver.
//!
//! Like LLVM ADCE's `markLiveInstructions`, newly demanded values walk their
//! operands once through a heap worklist, rather than propagating parameter
//! sets over every instruction (llvm/lib/Transforms/Scalar/ADCE.cpp). Unlike
//! ADCE, this is a conservative admission filter, not a proof or an IR edit:
//! whole-root aliases, mutations and unknown calls may mark extra parameters.
//! The existing origin proof must still establish each actual fold.
//!
//! Cost: O(resolved calls + argument edges + demanded values/locals and their
//! operands). Stores and control-flow indexes are built once per demanded
//! physical body, O(body rows + locals + operand/projection words). Root and
//! closure instances sharing that body share demand nodes, including captures.
//! With no find call, no body rows or local/store indexes are visited.

use std::cell::OnceCell;

use hd_base::{DefId, Hash128, HashMap, HashSet, InstId};
use hd_tir::ir::{Body, LocalStores, Op, PlaceRoot, Ref, Tag, Topology, Word, slots};

use crate::Target;

/// The selected ordinary body, before creating fact-context instances.
pub(crate) struct SelectedBody<'a> {
    pub id: InstId,
    pub body: &'a Body,
    pub sub: u32,
}

/// Absent entries mean every explicit formal is unused by finds. The caller
/// filters flags to declared Facts or &Facts; carrier aggregates stay runtime.
pub(crate) fn analyze(
    selected: &[SelectedBody<'_>],
    calls: &[HashMap<u32, Target>],
    target_ids: &HashMap<Hash128, InstId>,
    is_find: impl Fn(DefId) -> bool,
) -> HashMap<InstId, Vec<bool>> {
    solve(selected, calls, target_ids, &is_find).0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Node {
    Value(usize, u32),
    Local(usize, u32),
    Result(usize, u32),
}

impl Node {
    fn group(self) -> usize {
        match self {
            Self::Value(g, _) | Self::Local(g, _) | Self::Result(g, _) => g,
        }
    }
}

struct Control {
    returns: Vec<Vec<u32>>,
    breaks: HashMap<u32, Vec<u32>>,
}

struct Group<'a> {
    body: &'a Body,
    params: OnceCell<Vec<Vec<u32>>>,
    stores: OnceCell<LocalStores>,
    control: OnceCell<Control>,
}

impl Group<'_> {
    fn params(&self, sub: u32) -> &[u32] {
        self.params
            .get_or_init(|| {
                let mut params = vec![hd_tir::own::params(self.body)];
                params.extend(
                    (1..self.body.sub_root.len()).map(|s| self.body.sub_param_locals(s).to_vec()),
                );
                params
            })
            .get(sub as usize)
            .map_or(&[], Vec::as_slice)
    }
}

#[derive(Default)]
struct Work {
    #[cfg(test)]
    calls: usize,
    #[cfg(test)]
    nodes: usize,
    #[cfg(test)]
    edges: usize,
    #[cfg(test)]
    store_indexes: usize,
    #[cfg(test)]
    control_rows: usize,
}

fn solve(
    selected: &[SelectedBody<'_>],
    calls: &[HashMap<u32, Target>],
    target_ids: &HashMap<Hash128, InstId>,
    is_find: &impl Fn(DefId) -> bool,
) -> (HashMap<InstId, Vec<bool>>, Work) {
    let mut work = Work::default();
    let mut groups = Vec::new();
    let mut by_body = HashMap::default();
    let mut instances = HashMap::default();
    for s in selected {
        let g = *by_body
            .entry(std::ptr::from_ref(s.body))
            .or_insert_with(|| {
                let g = groups.len();
                groups.push(Group {
                    body: s.body,
                    params: OnceCell::new(),
                    stores: OnceCell::new(),
                    control: OnceCell::new(),
                });
                g
            });
        instances.insert(s.id, (g, s.sub));
    }
    let mut queue = Vec::new();
    for s in selected {
        let g = instances[&s.id].0;
        for (&row, target) in calls.get(s.id.idx()).into_iter().flatten() {
            #[cfg(test)]
            {
                work.calls += 1;
            }
            if call_item(target).is_some_and(is_find) {
                if let Some(&receiver) = s.body.call_args(row as usize).first() {
                    push_value(&mut queue, g, receiver);
                }
                if let Some(&(callee, sub)) = call_key(target)
                    .and_then(|key| target_ids.get(&key))
                    .and_then(|id| instances.get(id))
                    && let Some(&local) = groups[callee].params(sub).first()
                {
                    queue.push(Node::Local(callee, local));
                }
            }
        }
    }
    if queue.is_empty() {
        return (HashMap::default(), work);
    }
    // Only interprocedural edges are materialized. First-mark order cannot
    // affect boolean usefulness, so hash-map iteration needs no sorting.
    let mut edges = HashMap::<Node, Vec<Node>>::default();
    for s in selected {
        let parent = instances[&s.id].0;
        for (&row, target) in calls.get(s.id.idx()).into_iter().flatten() {
            #[cfg(test)]
            {
                work.calls += 1;
            }
            let Some(&(callee, sub)) = call_key(target)
                .and_then(|key| target_ids.get(&key))
                .and_then(|id| instances.get(id))
            else {
                continue;
            };
            if s.body.tags[row as usize] == Tag::Closure {
                continue;
            }
            let args = s.body.call_args(row as usize);
            if !args.is_empty() {
                for (&local, &value) in groups[callee].params(sub).iter().zip(args) {
                    if let Some(value) = Ref(value).as_inst() {
                        edges
                            .entry(Node::Local(callee, local))
                            .or_default()
                            .push(Node::Value(parent, value.0));
                    }
                }
            }
            edges
                .entry(Node::Value(parent, row))
                .or_default()
                .push(Node::Result(callee, sub));
        }
    }
    let mut seen = HashSet::default();
    let mut local_groups = HashSet::default();
    while let Some(node) = queue.pop() {
        if !seen.insert(node) {
            continue;
        }
        #[cfg(test)]
        {
            work.nodes += 1;
        }
        let mut next = edges.remove(&node).unwrap_or_default();
        let g = node.group();
        let group = &groups[g];
        let body = group.body;
        match node {
            Node::Local(_, local) => {
                local_groups.insert(g);
                let stores = group.stores.get_or_init(|| {
                    #[cfg(test)]
                    {
                        work.store_indexes += 1;
                    }
                    LocalStores::new(body)
                });
                next.extend(
                    stores[local as usize]
                        .iter()
                        .map(|&(row, _)| Node::Value(g, row)),
                );
            }
            Node::Result(_, sub) => {
                if let Some(&root) = body.sub_root.get(sub as usize) {
                    push_value(&mut next, g, root);
                }
                let control = control(group, &mut work);
                if let Some(returns) = control.returns.get(sub as usize) {
                    next.extend(returns.iter().map(|&row| Node::Value(g, row)));
                }
            }
            Node::Value(_, row) => {
                let i = row as usize;
                if i >= body.len() {
                    continue;
                }
                slots(body, i, |_, word, kind| {
                    if matches!(
                        kind,
                        Word::Value(_) | Word::Provider | Word::ProviderRef | Word::Block
                    ) {
                        push_value(&mut next, g, word);
                    }
                });
                let (a, b) = body.tags[i].operands();
                for (word, op) in [(body.data[i][0], a), (body.data[i][1], b)] {
                    if op == Op::Place
                        && let Some(place) = body.decode_place(word)
                        && let PlaceRoot::Local(local) = place.root
                    {
                        next.push(Node::Local(g, local.raw()));
                    }
                }
                if body.tags[i] == Tag::Closure {
                    let captures = body.record(body.data[i][1]);
                    if let [start, len, ..] = captures {
                        next.extend(
                            body.cap_local[*start as usize..(*start + *len) as usize]
                                .iter()
                                .map(|l| Node::Local(g, l.raw())),
                        );
                    }
                }
                if !body.label_inst.is_empty()
                    && let Some(breaks) = control(group, &mut work).breaks.get(&row)
                {
                    next.extend(breaks.iter().map(|&r| Node::Value(g, r)));
                }
            }
        }
        #[cfg(test)]
        {
            work.edges += next.len();
        }
        queue.extend(next);
    }
    let mut useful = HashMap::default();
    for s in selected {
        let g = instances[&s.id].0;
        if !local_groups.contains(&g) {
            continue;
        }
        let params: Vec<_> = groups[g]
            .params(s.sub)
            .iter()
            .map(|&l| seen.contains(&Node::Local(g, l)))
            .collect();
        if params.contains(&true) {
            useful.insert(s.id, params);
        }
    }
    (useful, work)
}

fn push_value(nodes: &mut Vec<Node>, group: usize, value: u32) {
    if let Some(value) = Ref(value).as_inst() {
        nodes.push(Node::Value(group, value.0));
    }
}

fn control<'a>(group: &'a Group<'_>, work: &mut Work) -> &'a Control {
    #[cfg(not(test))]
    let _ = &work;
    group.control.get_or_init(|| {
        let topo = Topology::new(group.body);
        let mut returns = vec![Vec::new(); group.body.sub_root.len()];
        let mut breaks = HashMap::<u32, Vec<u32>>::default();
        for i in 0..group.body.len() {
            #[cfg(test)]
            {
                work.control_rows += 1;
            }
            if group.body.tags[i] == Tag::Return {
                returns[topo.sub[i] as usize].push(hd_tir::ir::u32_of(i));
            } else if group.body.tags[i] == Tag::Break
                && let Some(&target) = group.body.label_inst.get(group.body.data[i][0] as usize)
            {
                breaks
                    .entry(target)
                    .or_default()
                    .push(hd_tir::ir::u32_of(i));
            }
        }
        Control { returns, breaks }
    })
}

fn call_item(target: &Target) -> Option<DefId> {
    match target {
        Target::Call(c)
        | Target::Default { call: c, .. }
        | Target::CrossingNumber { call: c, .. } => Some(c.item),
        _ => None,
    }
}

fn call_key(target: &Target) -> Option<Hash128> {
    match target {
        Target::Call(c)
        | Target::Default { call: c, .. }
        | Target::CrossingNumber { call: c, .. } => Some(c.key),
        Target::KnownClosure(key) | Target::Closure(key) => Some(*key),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CallTarget, TargetKind};
    use hd_base::{NodeIdx, Symbol};
    use hd_tir::ir::{
        BodyKind, Callee, CaptureMode, NONE, Place, Proj, Providers, TirBuilder, local_flags,
        ref_word,
    };
    use hd_types::{InternPool, Ty, TyList};

    const FIND: DefId = DefId::from_raw(90_000);

    fn call(b: &mut TirBuilder, def: DefId, args: &[Ref]) -> Ref {
        b.call(
            &Callee::Item {
                def,
                targs: TyList::EMPTY,
            },
            args,
            Providers::None,
            Ty::I32,
            NodeIdx::NONE,
        )
    }

    fn parameter(b: &mut TirBuilder, ty: Ty) -> hd_base::LocalId {
        b.local(ty, Symbol::NONE, local_flags::PARAM, NodeIdx::NONE)
    }

    fn maps(bodies: &[Body]) -> (Vec<HashMap<u32, Target>>, HashMap<Hash128, InstId>) {
        let ids = bodies
            .iter()
            .enumerate()
            .map(|(i, b)| {
                (
                    Hash128(u128::from(b.item.raw())),
                    InstId::from_raw(hd_tir::ir::u32_of(i)),
                )
            })
            .collect();
        let calls = bodies
            .iter()
            .map(|b| {
                (0..b.len())
                    .filter_map(|i| {
                        if !b.tags[i].is_call() {
                            return None;
                        }
                        let Callee::Item { def, targs } = b.callee(i)? else {
                            return None;
                        };
                        Some((
                            hd_tir::ir::u32_of(i),
                            Target::Call(CallTarget {
                                key: Hash128(u128::from(def.raw())),
                                item: def,
                                args: targs,
                                ret: Ty::I32,
                                kind: TargetKind::Instance,
                                lends: 0,
                            }),
                        ))
                    })
                    .collect()
            })
            .collect();
        (calls, ids)
    }

    fn forwarding(item: DefId, width: usize, callee: DefId, finds: bool) -> Body {
        let mut b = TirBuilder::new(item, BodyKind::Fn);
        let params: Vec<_> = (0..width).map(|_| parameter(&mut b, Ty::I32)).collect();
        let block = b.open_block();
        let args: Vec<_> = params
            .iter()
            .map(|&p| b.get(p, hd_tir::ir::ReadMode::Copy, Ty::I32, NodeIdx::NONE))
            .collect();
        let result = call(&mut b, callee, &args);
        if finds {
            for &arg in &args {
                call(&mut b, FIND, &[arg]);
            }
        }
        let root = b.close_block(block, Some(result), Ty::I32, NodeIdx::NONE);
        b.finish(root, &[]).expect("forwarding TIR")
    }

    #[test]
    fn recursive_forwarding_marks_each_node_once_at_width_and_depth() {
        let mut measurements = Vec::new();
        for width in [100, 1_000] {
            let depth = 20;
            let bodies: Vec<_> = (0..depth)
                .map(|i| {
                    forwarding(
                        DefId::from_raw(i + 1),
                        width,
                        DefId::from_raw((i + 1) % depth + 1),
                        i + 1 == depth,
                    )
                })
                .collect();
            let selected: Vec<_> = bodies
                .iter()
                .enumerate()
                .map(|(i, body)| SelectedBody {
                    id: InstId::from_raw(hd_tir::ir::u32_of(i)),
                    body,
                    sub: 0,
                })
                .collect();
            let (calls, ids) = maps(&bodies);
            let (useful, work) = solve(&selected, &calls, &ids, &|d| d == FIND);
            assert_eq!(useful.len(), depth as usize);
            for s in &selected {
                assert_eq!(useful[&s.id], vec![true; width]);
            }
            assert_eq!(work.nodes, 2 * width * depth as usize);
            assert_eq!(work.edges, 2 * width * depth as usize);
            assert_eq!(work.store_indexes, depth as usize);
            assert_eq!(work.control_rows, 0);
            assert_eq!(work.calls, 2 * (width + depth as usize));
            measurements.push(work);
        }
        assert_eq!(measurements[1].nodes, 10 * measurements[0].nodes);
        assert_eq!(measurements[1].edges, 10 * measurements[0].edges);
    }

    #[test]
    fn no_find_does_not_index_or_walk_bodies() {
        let bodies = [forwarding(
            DefId::from_raw(1),
            1_000,
            DefId::from_raw(1),
            false,
        )];
        let selected = [SelectedBody {
            id: InstId::from_raw(0),
            body: &bodies[0],
            sub: 0,
        }];
        let (calls, ids) = maps(&bodies);
        let (useful, work) = solve(&selected, &calls, &ids, &|d| d == FIND);
        assert!(useful.is_empty());
        assert_eq!(work.calls, 1);
        assert_eq!(
            work.nodes + work.edges + work.store_indexes + work.control_rows,
            0
        );
        assert!(analyze(&selected, &calls, &ids, |d| d == FIND).is_empty());
    }

    #[test]
    fn aliases_projections_and_unknown_results_keep_the_source_parameter() {
        let pool = InternPool::default();
        let pair = pool.product(pool.list(&[Ty::I32]), None);
        let reference = pool.reference(pair, false, false);
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let p = parameter(&mut b, pair);
        parameter(&mut b, Ty::I32);
        let held = b.local(pair, Symbol::NONE, 0, NodeIdx::NONE);
        let alias = b.local(reference, Symbol::NONE, 0, NodeIdx::NONE);
        let block = b.open_block();
        let value = b.get(p, hd_tir::ir::ReadMode::Copy, pair, NodeIdx::NONE);
        b.set(held, value, NodeIdx::NONE);
        let place = b.place(&Place::local(held));
        let borrow = b.emit(Tag::Ref, place, ref_word::LOCAL, reference, NodeIdx::NONE);
        b.set(alias, borrow, NodeIdx::NONE);
        let source = b.get(alias, hd_tir::ir::ReadMode::Copy, reference, NodeIdx::NONE);
        let place = b.place(&Place {
            root: PlaceRoot::Value(source),
            proj: vec![Proj::Deref, Proj::Field(0)],
        });
        let field = b.emit(Tag::Read, place, 0, Ty::I32, NodeIdx::NONE);
        let unknown = call(&mut b, DefId::from_raw(70_000), &[field]);
        let result = call(&mut b, FIND, &[unknown]);
        let root = b.close_block(block, Some(result), Ty::I32, NodeIdx::NONE);
        let bodies = [b.finish(root, &[]).expect("alias/projection TIR")];
        let selected = [SelectedBody {
            id: InstId::from_raw(0),
            body: &bodies[0],
            sub: 0,
        }];
        let (calls, ids) = maps(&bodies);
        let (useful, work) = solve(&selected, &calls, &ids, &|d| d == FIND);
        assert_eq!(useful[&selected[0].id], [true, false]);
        assert_eq!(work.store_indexes, 1);
    }

    #[test]
    fn a_demanded_call_result_reaches_explicit_returns_and_break_values() {
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let p = parameter(&mut b, Ty::I32);
        let block = b.open_block();
        let lp = b.open_loop();
        let inner = b.open_block();
        let value = b.get(p, hd_tir::ir::ReadMode::Copy, Ty::I32, NodeIdx::NONE);
        b.emit(Tag::Break, lp.0.raw(), value.0, Ty::NEVER, NodeIdx::NONE);
        let body = b.close_block(inner, None, Ty::VOID, NodeIdx::NONE);
        let result = b.close_loop(lp, body, Ty::I32, NodeIdx::NONE);
        b.emit(Tag::Return, result.0, NONE, Ty::NEVER, NodeIdx::NONE);
        let root = b.close_block(block, None, Ty::NEVER, NodeIdx::NONE);
        let producer = b.finish(root, &[]).expect("return/break TIR");
        let mut b = TirBuilder::new(DefId::from_raw(2), BodyKind::Fn);
        let p = parameter(&mut b, Ty::I32);
        parameter(&mut b, Ty::I32);
        let block = b.open_block();
        let value = b.get(p, hd_tir::ir::ReadMode::Copy, Ty::I32, NodeIdx::NONE);
        let result = call(&mut b, producer.item, &[value]);
        let result = call(&mut b, FIND, &[result]);
        let root = b.close_block(block, Some(result), Ty::I32, NodeIdx::NONE);
        let bodies = [producer, b.finish(root, &[]).expect("return consumer TIR")];
        let selected: Vec<_> = bodies
            .iter()
            .enumerate()
            .map(|(i, body)| SelectedBody {
                id: InstId::from_raw(hd_tir::ir::u32_of(i)),
                body,
                sub: 0,
            })
            .collect();
        let (calls, ids) = maps(&bodies);
        let (useful, work) = solve(&selected, &calls, &ids, &|d| d == FIND);
        assert_eq!(useful[&selected[0].id], [true]);
        assert_eq!(useful[&selected[1].id], [true, false]);
        assert!(work.control_rows >= bodies[0].len());
    }

    #[test]
    fn known_closure_parameters_and_shared_captures_reach_enclosing_formals() {
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let captured = parameter(&mut b, Ty::I32);
        let actual = parameter(&mut b, Ty::I32);
        let inner_param = parameter(&mut b, Ty::I32);
        let block = b.open_block();
        let sub = b.open_sub(&[inner_param]);
        b.capture(sub, captured);
        let inner = b.open_block();
        let capture = b.get(captured, hd_tir::ir::ReadMode::Copy, Ty::I32, NodeIdx::NONE);
        call(&mut b, FIND, &[capture]);
        let arg = b.get(
            inner_param,
            hd_tir::ir::ReadMode::Copy,
            Ty::I32,
            NodeIdx::NONE,
        );
        let result = call(&mut b, FIND, &[arg]);
        let inner = b.close_block(inner, Some(result), Ty::I32, NodeIdx::NONE);
        let closure = b.close_sub(sub, inner, Ty::I32, NodeIdx::NONE);
        let arg = b.get(actual, hd_tir::ir::ReadMode::Copy, Ty::I32, NodeIdx::NONE);
        let args = b.call_args_record(&[arg], Providers::None);
        let result = b.emit(Tag::CallValue, closure.0, args, Ty::I32, NodeIdx::NONE);
        let root = b.close_block(block, Some(result), Ty::I32, NodeIdx::NONE);
        let body = b.finish(root, &[CaptureMode::Copy]).expect("closure TIR");
        let selected = [
            SelectedBody {
                id: InstId::from_raw(0),
                body: &body,
                sub: 0,
            },
            SelectedBody {
                id: InstId::from_raw(1),
                body: &body,
                sub: 1,
            },
        ];
        let (mut calls, mut ids) = maps(std::slice::from_ref(&body));
        let all = calls.pop().expect("one map");
        let mut inner = HashMap::default();
        let mut outer = HashMap::default();
        let topo = Topology::new(&body);
        for (row, target) in all {
            if topo.sub[row as usize] == 1 {
                inner.insert(row, target);
            } else {
                outer.insert(row, target);
            }
        }
        let closure_key = Hash128(2);
        ids.insert(closure_key, InstId::from_raw(1));
        outer.insert(result.0, Target::KnownClosure(closure_key));
        let (useful, work) = solve(&selected, &[outer, inner], &ids, &|d| d == FIND);
        assert_eq!(useful[&selected[0].id], [true, true]);
        assert_eq!(useful[&selected[1].id], [true]);
        assert_eq!(work.store_indexes, 1, "shared root/capture local index");
    }
}
