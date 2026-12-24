//! Full unrolling of proven counted loops, before ownership elaboration.
//!
//! LLVM `LoopUnrollPass::analyzeLoopUnrollCost` follows only the feasible
//! successor of a constant switch. As in SCCP, take that decision before
//! duplicating a region. TIR has structured blocks, so here each indexed
//! switch supplies exactly one child block to the copier. The ordinary
//! constant folder sees the resulting straight-line code.
//!
//! The budget is the input's row and operand volume, shared by the entire
//! body. An attempted copy spends its row and operand costs even on failure.
//! No input-independent trip threshold, nested expansion or retry. One
//! indexed pass over candidate loops and a single reorder for the body.

use crate::prove::unroll::Trip;
use hd_base::{HashMap, HashSet};
use hd_tir::ir::{Body, Coercion, NONE, Op, Providers, Ref, Regions, Tag, Topology, place, u32_of};
use hd_types::Ty;

/// Expand proven loops in one instance. The induction proof and the
/// rewrite share the same dominance and loop-ownership information.
///
/// # Errors
/// A selected TIR region could not be remapped.
pub fn run(b: &mut Body, target: hd_base::WasmTarget) -> Result<bool, String> {
    if !b.tags.contains(&Tag::Loop) {
        return Ok(false);
    }
    let proof = crate::prove::unroll::Index::new(b, target);
    let mut loops = Vec::new();
    for (row, &tag) in b.tags.iter().enumerate() {
        if tag != Tag::Loop {
            continue;
        }
        let at = u32_of(row);
        if let Some(trip) = proof.exact(at) {
            loops.push(trip);
        }
    }
    let (topo, nest) = proof.into_parts();
    expand(b, &topo, &nest, &loops)
}

struct Dispatch {
    offset: u32,
    arms: HashMap<u32, u32>,
    default: u32,
}

struct Index {
    test: u32,
    trips: u32,
    descending: bool,
    exits_on_true: bool,
    terminal: Option<(u32, u32)>,
    terminal_arms: HashSet<u32>,
    arms: [u32; 2],
    reads: HashMap<u32, u32>,
    switches: HashMap<u32, Dispatch>,
    /// Direct members, except the arms of decided switches. The chosen
    /// member is restored before its owner in each iteration.
    blocks: HashMap<u32, Vec<u32>>,
}

impl Index {
    fn ordinal(&self, iteration: u32, offset: u32) -> u32 {
        // Arithmetic here is in the guest usize width. A reachable
        // post-step read is strictly before the final header visit.
        let phase = iteration.wrapping_add(offset);
        if self.descending {
            self.trips.wrapping_sub(phase)
        } else {
            phase
        }
    }

    fn new(
        b: &Body,
        topo: &Topology,
        rows: &[u32],
        counted: &Trip,
        forwarders: &[u32],
    ) -> Option<Self> {
        let reads: HashMap<_, _> = counted.reads.iter().copied().collect();
        // Dispatch may read an ordinal through a transparent coercion or
        // a scope result. Keep this knowledge separate from `reads`: a
        // scope can run effects before yielding that ordinal, and must NOT
        // be replaced with a constant when the region is copied.
        let mut selectors = reads.clone();
        let mut switches = HashMap::default();
        for &row in rows {
            let i = row as usize;
            let tag = b.tags[i];
            // The loop's backedge must be its sole latch. Closures have
            // separate bodies and defers have scope-local registration.
            if matches!(tag, Tag::Closure | Tag::Defer | Tag::Continue | Tag::Loop)
                || tag.is_await()
            {
                return None;
            }
            let [selector, record] = b.data[i];
            let alias = if tag == Tag::Coerce && b.same_value_coercion(i) {
                Some(selector)
            } else if tag == Tag::Scope {
                forwarders.get(i).copied().filter(|&v| v != NONE)
            } else {
                None
            };
            if let Some(offset) = alias.and_then(|value| selectors.get(&value).copied()) {
                selectors.insert(row, offset);
            }
            if tag == Tag::SwitchInt
                && let Some(&offset) = selectors.get(&selector)
            {
                let (&default, cases) = b.record(record).split_last()?;
                let mut arms = HashMap::default();
                for &[key, block] in cases.as_chunks::<2>().0 {
                    arms.entry(key).or_insert(block);
                }
                switches.insert(
                    row,
                    Dispatch {
                        offset,
                        arms,
                        default,
                    },
                );
            }
        }
        let mut blocks = HashMap::default();
        let mut terminal_arms = HashSet::default();
        for &row in rows {
            let i = row as usize;
            if b.tags[i] == Tag::Block {
                let members = b
                    .record(b.data[i][0])
                    .iter()
                    .copied()
                    .filter(|&m| {
                        let owner = topo.owner[m as usize];
                        if counted.terminal.is_some_and(|(switch, _)| switch == owner) {
                            terminal_arms.insert(m);
                        }
                        owner != counted.test && !switches.contains_key(&owner)
                    })
                    .collect();
                blocks.insert(row, members);
            }
        }
        let arms = b.record(b.data[counted.test as usize][1]);
        Some(Self {
            test: counted.test,
            trips: counted.trips,
            descending: counted.descending,
            exits_on_true: counted.exits_on_true,
            terminal: counted.terminal,
            terminal_arms,
            arms: [*arms.first()?, arms.get(1).copied().unwrap_or(NONE)],
            reads,
            switches,
            blocks,
        })
    }

    /// Postorder of the live blocks. The explicit stack contains one
    /// marker per visited statement and one exit per entered block.
    fn select(
        &self,
        block: u32,
        iteration: u32,
        costs: &[(usize, usize)],
        budget: &mut usize,
    ) -> Option<Iteration> {
        let mut rows = Vec::new();
        let mut chosen = HashMap::default();
        let mut blocks = Vec::new();
        let mut stack = vec![(block, false)];
        while let Some((row, exit)) = stack.pop() {
            if exit {
                rows.push(row);
                continue;
            }
            let (ordinary, side) = costs[row as usize];
            *budget = budget.checked_sub(side)?;
            if let Some(members) = self.blocks.get(&row) {
                *budget = budget.checked_sub(1 + members.len())?;
                stack.push((row, true));
                let mut live = Vec::with_capacity(members.len());
                for &m in members {
                    // The final visit may still run effects after the
                    // comparison and before the routed exit. Keep those,
                    // then select the proved transfer and end this block.
                    if iteration == self.trips
                        && let Some((switch, arm)) = self.terminal
                    {
                        if self.terminal_arms.contains(&m) {
                            continue;
                        }
                        if m == switch {
                            live.extend([arm, m]);
                            chosen.insert(m, arm);
                            break;
                        }
                    }
                    if m == self.test {
                        let final_visit = iteration == self.trips;
                        let arm = self.arms[usize::from(final_visit != self.exits_on_true)];
                        if arm != NONE {
                            live.push(arm);
                        }
                        live.push(m);
                        if final_visit {
                            break;
                        }
                        continue;
                    }
                    if let Some(dispatch) = self.switches.get(&m) {
                        let key = self.ordinal(iteration, dispatch.offset);
                        let arm = *dispatch.arms.get(&key).unwrap_or(&dispatch.default);
                        if arm == NONE {
                            return None;
                        }
                        live.push(arm);
                        chosen.insert(m, arm);
                    }
                    live.push(m);
                }
                stack.extend(live.iter().rev().map(|&m| (m, false)));
                blocks.push((row, live));
            } else {
                let price = if chosen.contains_key(&row) {
                    2
                } else {
                    ordinary
                };
                *budget = budget.checked_sub(price)?;
                rows.push(row);
            }
        }
        Some(Iteration {
            rows,
            blocks,
            chosen,
        })
    }
}

struct Iteration {
    rows: Vec<u32>,
    blocks: Vec<(u32, Vec<u32>)>,
    chosen: HashMap<u32, u32>,
}

/// Copy only the selected record words. Scratch has the original row
/// numbers and fresh record offsets for this iteration. Its scalar and
/// branch rows are patched anew each time they are visited.
fn append(
    scratch: &mut Body,
    out: &mut Body,
    topo: &Topology,
    copies: &Regions,
    index: &Index,
    iteration: u32,
    selected: Iteration,
) -> Result<(), String> {
    let extra = scratch.extra.len();
    for (row, live) in selected.blocks {
        let record = scratch.push_record(&live);
        scratch.data[row as usize][0] = record;
    }
    for (row, arm) in selected.chosen {
        let record = scratch.push_record(&[arm]);
        scratch.data[row as usize][1] = record;
    }
    let branch = usize::from((iteration == index.trips) != index.exits_on_true);
    let mut arms = [NONE; 2];
    arms[branch] = index.arms[branch];
    scratch.data[index.test as usize][1] = scratch.push_record(&arms);
    let identity = scratch.push_record(&[Coercion::Identity as u32, NONE]);
    for &row in &selected.rows {
        if let Some(&offset) = index.reads.get(&row) {
            let i = row as usize;
            let value = u64::from(index.ordinal(iteration, offset));
            let word = Ref::konst(u32_of(out.consts.len()));
            out.consts.push((scratch.ty[i], value));
            scratch.tags[i] = Tag::Coerce;
            scratch.data[i] = [word.0, identity];
        }
    }
    copies.append(scratch, topo, &selected.rows, out)?;
    scratch.extra.truncate(extra);
    Ok(())
}

fn price(b: &Body, i: usize) -> usize {
    let tag = b.tags[i];
    let (x, y) = tag.operands();
    let mut words = 1;
    for (op, word) in [x, y].into_iter().zip(b.data[i]) {
        if word == NONE {
            continue;
        }
        if matches!(op, Op::Record | Op::Values | Op::Blocks)
            || (op == Op::Place && word & place::BARE_LOCAL == 0)
            || (op == Op::Meta && matches!(tag, Tag::ItemRef | Tag::ProviderGet))
        {
            words += b.record(word).len();
        }
    }
    if tag.is_call()
        && let Providers::Pairs(p) = b.call_providers(i)
    {
        words += p.len as usize;
    }
    words
}

/// Replace each loop with a labelled scope. A full unroll executes the
/// header one final time, including any effects of the exit path. A break
/// retains its destination, now the enclosing scope's block. Each copied
/// body keeps its own scope, including its own exit and drop edges.
fn expand(
    b: &mut Body,
    topo: &Topology,
    nest: &hd_tir::ir::Nest,
    loops: &[Trip],
) -> Result<bool, String> {
    if loops.is_empty() {
        return Ok(false);
    }
    let mut plans = Vec::new();
    let n = b.len();
    let regions = Regions::new(b);
    let costs: Vec<_> = (0..n)
        .map(|i| (price(b, i), regions.side_cost(u32_of(i))))
        .collect();
    // Shared across all candidate loops; never rescan the complete body
    // for each scope result or each failed loop.
    let forwarders = b.scope_forwarders(|| {});
    // At most one original body's worth of growth. Count both the
    // replacement of the existing region and the additional rows.
    let mut budget = costs
        .iter()
        .fold(n.saturating_add(b.extra.len()), |sum, &(_, side)| {
            sum.saturating_add(side)
        })
        .saturating_mul(2);
    let limit = budget;
    // Copies share local storage. A named borrowed parameter records
    // exactly one argument in that storage. Repeating its definition
    // would associate the same local with two distinct SSA values.
    let mut named = vec![false; n];
    for &(parameter, argument) in &b.inlined.borrowed {
        if parameter.raw() != NONE
            && let Some(mark) = named.get_mut(argument as usize)
        {
            *mark = true;
        }
    }
    let mut selected = vec![false; n];
    for counted in loops {
        let at = counted.at as usize;
        let [block, latch] = b.data[at];
        if latch != NONE
            || b.ty[at] != Ty::VOID
            || topo.label_of[at] == NONE
            || counted.trips as usize >= budget
        {
            continue;
        }
        let rows = nest.own(counted.at);
        let Some(index) = Index::new(b, topo, rows, counted, &forwarders) else {
            continue;
        };
        let mut copies = Vec::new();
        for k in 0..=counted.trips {
            let Some(copy) = index.select(block, k, &costs, &mut budget) else {
                break;
            };
            if copy.rows.iter().any(|&row| {
                named[row as usize] && std::mem::replace(&mut selected[row as usize], true)
            }) {
                break;
            }
            copies.push(copy);
        }
        if copies.len() == counted.trips as usize + 1 {
            plans.push((at, index, copies));
        }
    }
    hd_mono::work::unroll_work(limit, budget);
    if plans.is_empty() {
        return Ok(false);
    }
    let mut scratch = b.clone();
    if b.anchors.is_empty() {
        b.anchors.extend(0..u32_of(n));
    }
    let mut removed = vec![false; n];
    let mut before = HashMap::default();
    let empty = b.push_record(&[]);
    for (at, index, copies) in plans {
        let block = b.data[at][0] as usize;
        for &row in nest.own(u32_of(at)) {
            removed[row as usize] = true;
        }
        removed[block] = false;
        let mut members = Vec::new();
        let first = b.len();
        for (k, selected) in copies.into_iter().enumerate() {
            append(&mut scratch, b, topo, &regions, &index, u32_of(k), selected)?;
            let copied_block = u32_of(b.len() - 1);
            members.extend([copied_block, u32_of(b.len())]);
            b.tags.push(Tag::Scope);
            b.ty.push(Ty::VOID);
            b.syn.push(b.syn[at]);
            b.anchors.push(b.anchor(u32_of(at)));
            b.data.push([copied_block, empty]);
        }
        before.insert(block, u32_of(first)..u32_of(b.len()));
        b.label_inst[topo.label_of[at] as usize] = u32_of(block);
        b.tags[at] = Tag::Scope;
        b.data[at] = [u32_of(block), empty];
        b.ty[block] = Ty::VOID;
        b.data[block] = [b.push_record(&members), NONE];
    }
    let mut order = Vec::with_capacity(b.len());
    for (i, gone) in removed.into_iter().enumerate() {
        if let Some(rows) = before.remove(&i) {
            order.extend(rows);
        }
        if !gone {
            order.push(u32_of(i));
        }
    }
    hd_tir::own::reorder(b, &order, &mut Vec::new())?;
    hd_tir::own::compact_labels(b);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_tir::ir::{BodyKind, Nest, PrimOp, ReadMode, TirBuilder, verify_checked};
    use hd_types::Prim;

    const AT: NodeIdx = NodeIdx::NONE;

    fn dispatch(width: u32, depth: u32) -> (Body, Trip) {
        dispatch_coerced(width, depth, 0)
    }

    fn dispatch_coerced(width: u32, depth: u32, alias_depth: usize) -> (Body, Trip) {
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let root = b.open_block();
        let ty = Ty::prim(Prim::Usize);
        let counter = b.local(ty, Symbol::NONE, 0, AT);
        let zero = b.const_value(ty, 0);
        let one = b.const_value(ty, 1);
        let end = b.const_value(ty, u64::from(width));
        b.set(counter, zero, AT);
        let lp = b.open_loop();
        let block = b.open_block();
        let current = b.get(counter, ReadMode::Copy, ty, AT);
        let cond = b.prim(PrimOp::Lt as u32, &[current, end], Ty::BOOL, AT);
        let yes = b.open_block();
        let yes = b.close_block(yes, None, Ty::VOID, AT);
        let no = b.open_block();
        b.emit(Tag::Break, lp.0.raw(), NONE, Ty::NEVER, AT);
        let no = b.close_block(no, None, Ty::NEVER, AT);
        let arms = b.refs_record(&[yes, no]);
        let test = b.emit(Tag::If, cond.0, arms, Ty::VOID, AT).0;
        let mut cases = Vec::new();
        for k in 0..width {
            let arm = b.open_block();
            let mut scopes = Vec::new();
            for _ in 0..depth {
                scopes.push((b.open_scope(), b.open_block()));
            }
            let operand = b.const_value(ty, u64::from(k));
            let mut v = current;
            for _ in 0..16 {
                v = b.prim(PrimOp::Add as u32, &[v, operand], ty, AT);
            }
            while let Some((scope, inner)) = scopes.pop() {
                let inner = b.close_block(inner, None, Ty::VOID, AT);
                b.close_scope(scope, inner, Ty::VOID, AT);
            }
            let arm = b.close_block(arm, None, Ty::VOID, AT);
            cases.extend([k, arm.0]);
        }
        let other = b.open_block();
        let other = b.close_block(other, None, Ty::VOID, AT);
        cases.push(other.0);
        let arms = b.words_record(&cases);
        let mut selector = current;
        for _ in 0..alias_depth {
            selector = b.coerce(Coercion::Identity, NONE, selector, ty, AT);
        }
        b.emit(Tag::SwitchInt, selector.0, arms, Ty::VOID, AT);
        let next = b.prim(PrimOp::Add as u32, &[current, one], ty, AT);
        b.set(counter, next, AT);
        let block = b.close_block(block, None, Ty::VOID, AT);
        let at = b.close_loop(lp, block, Ty::VOID, AT).0;
        let root = b.close_block(root, None, Ty::VOID, AT);
        let body = b.finish_tolerating(root, &[], &[22]).expect("dispatch");
        (
            body,
            Trip {
                at,
                trips: width,
                descending: false,
                test,
                exits_on_true: false,
                terminal: None,
                reads: vec![(current.0, 0)],
            },
        )
    }

    #[test]
    fn expansion_refused_at_the_size_bound_leaves_the_whole_loop() -> Result<(), String> {
        let (mut body, mut counted) = dispatch(2, 0);
        let topo = Topology::new(&body);
        let nest = Nest::new(&body, &topo);
        let rows = body.len();
        let words = body.extra.len();
        // A trip count smaller than the available word budget, but
        // whose copies would exceed that budget.
        counted.trips = u32_of(rows);
        assert!(!expand(&mut body, &topo, &nest, &[counted])?);
        assert_eq!((body.len(), body.extra.len()), (rows, words));
        assert!(body.tags.contains(&Tag::Loop));
        Ok(())
    }

    #[test]
    fn repeated_arguments_keep_a_unique_borrowed_parameter() -> Result<(), String> {
        for local in [0, NONE] {
            let (mut b, counted) = dispatch(16, 0);
            let row = counted.reads[0].0;
            b.inlined
                .borrowed
                .push((hd_base::LocalId::from_raw(local), row));
            let topo = Topology::new(&b);
            let nest = Nest::new(&b, &topo);
            assert_eq!(expand(&mut b, &topo, &nest, &[counted])?, local == NONE);
            if local != NONE {
                assert_eq!(b.inlined.borrowed.len(), 1);
                assert!(b.tags.contains(&Tag::Loop));
            }
        }
        Ok(())
    }

    #[test]
    fn repeated_side_tables_spend_the_shared_budget() -> Result<(), String> {
        for width in [100, 1000] {
            let (mut b, counted) = dispatch(width, 0);
            let row = counted.reads[0].0;
            let size = b.len() + b.extra.len();
            b.fallback.resize(size, [row, 0]);
            let topo = Topology::new(&b);
            let nest = Nest::new(&b, &topo);
            assert!(!expand(&mut b, &topo, &nest, &[counted])?);
            assert_eq!(b.fallback.len(), size);
        }
        Ok(())
    }

    #[test]
    fn width_and_depth_cost_only_the_selected_regions() -> Result<(), String> {
        for (width, depth) in [(100, 0), (1000, 0), (1, 1000)] {
            let (mut b, counted) = dispatch(width, depth);
            let topo = Topology::new(&b);
            let nest = Nest::new(&b, &topo);
            let index = Index::new(
                &b,
                &topo,
                nest.own(counted.at),
                &counted,
                &b.scope_forwarders(|| {}),
            )
            .expect("index");
            let costs: Vec<_> = (0..b.len()).map(|i| (price(&b, i), 0)).collect();
            let limit = 2 * (b.len() + b.extra.len());
            let mut budget = limit;
            let mut visits = 0;
            for k in 0..=width {
                visits += index
                    .select(b.data[counted.at as usize][0], k, &costs, &mut budget)
                    .expect("fits")
                    .rows
                    .len();
            }
            assert!(visits <= limit - budget);
            assert!(run(&mut b, hd_base::WasmTarget::Wasm32)?);
            assert!(!b.tags.contains(&Tag::Loop));
            assert_eq!(
                b.tags.iter().filter(|&&t| t == Tag::SwitchInt).count(),
                width as usize
            );
            assert_eq!(
                b.tags.iter().filter(|&&t| t == Tag::Prim).count(),
                18 * width as usize + 1
            );
            // As in the inliner tests, verify the checker projection
            // after checking the additional source anchor column.
            assert_eq!(b.anchors.len(), b.len());
            assert!(b.anchors.iter().all(|&a| (a as usize) < costs.len()));
            b.anchors.clear();
            let errors = verify_checked(&b);
            assert!(errors.is_empty(), "{:?}", errors.first());
        }
        Ok(())
    }
    #[test]
    fn dispatch_selection_follows_coercions_without_extra_rounds() {
        for depth in [1, 100, 1000] {
            let (b, counted) = dispatch_coerced(3, 0, depth);
            let topo = Topology::new(&b);
            let nest = Nest::new(&b, &topo);
            let forwarders = b.scope_forwarders(|| {});
            let index = Index::new(&b, &topo, nest.own(counted.at), &counted, &forwarders).unwrap();
            assert_eq!(index.switches.len(), 1);
            let (&switch, dispatch) = index.switches.iter().next().unwrap();
            let costs: Vec<_> = (0..b.len()).map(|i| (price(&b, i), 0)).collect();
            for ordinal in 0..3 {
                let mut budget = 2 * (b.len() + b.extra.len());
                let selected = index
                    .select(b.data[counted.at as usize][0], ordinal, &costs, &mut budget)
                    .unwrap();
                assert_eq!(selected.chosen[&switch], dispatch.arms[&ordinal]);
            }
            // Alias facts select the arm; only actual induction reads are
            // substituted. A scope/other alias must retain its evaluation.
            assert_eq!(index.reads.len(), 1);
        }
    }
}
