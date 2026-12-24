//! Void continuation forwarding before pricing (#3039).
//!
//! LLVM's `TryToSimplifyUncondBranchFromEmptyBlock` redirects predecessors
//! through empty forwarders. Here lexical scopes remain: only a void Break's
//! destination changes, through continuations that do nothing but break to
//! an ancestor. Thus the same scopes exit in the same order. No values,
//! suites, loan operations, loop backedges or ordinary instructions move.
//!
//! One topology/nest, fixed linear row censuses and a static ancestor forest with
//! path compression. O(rows + operand/label edges); no native recursion,
//! retries or new limit. Extra scratch: three u32 and one bool per row,
//! one u32 and one bool per label, besides existing Topology/Nest.
//! The preceding constant-return merge additionally uses existing SCCP's
//! scalar result column and four u32 columns per row, six bytes per label.

use hd_tir::ir::{Body, NONE, Nest, Op, Phase, Tag, Topology, u32_of};
use hd_types::Ty;

#[path = "control/values.rs"]
mod values;

/// Redirect only no-value void breaks through proven forwarding scopes.
/// Runs on checked TIR; ownership/cancellation tables are not label-local.
pub fn run(b: &mut Body, t: hd_base::WasmTarget) -> Result<bool, String> {
    let merged = values::run(b, t)?;
    Ok(voids(b) || merged)
}

fn voids(b: &mut Body) -> bool {
    if b.phase != Phase::Checked
        || !b.exit_drops.is_empty()
        || !b.storage.is_empty()
        || !b.cancel.is_empty()
        || !b.exit_tree.is_empty()
        || !b.exits.is_empty()
        || !b.exit_empty.is_empty()
        || b.label_inst.is_empty()
    {
        return false;
    }
    let mut used = vec![false; b.label_inst.len()];
    let redirected = b.tags.contains(&Tag::Break) && redirect(b, &mut used);
    used.fill(false);
    clear_unused(b, &mut used) || redirected
}

fn redirect(b: &mut Body, used: &mut [bool]) -> bool {
    let n = b.len();
    let topo = Topology::new(b);
    let nest = Nest::new(b, &topo);
    let parent = |i: usize| {
        if b.tags[i] == Tag::Block {
            if topo.is_root[i] { NONE } else { topo.owner[i] }
        } else {
            topo.blk[i]
        }
    };
    // After each executable member, without non-executing owned block
    // declarations or empty, unlabelled markers left by ordinary DCE.
    let mut following = vec![NONE; n];
    for i in 0..n {
        charge(1);
        if b.tags[i] != Tag::Block {
            continue;
        }
        let mut after = NONE;
        for &m in b.record(b.data[i][0]).iter().rev() {
            charge(1);
            following[m as usize] = after;
            let j = m as usize;
            let declaration = b.tags[j] == Tag::Block
                && (topo.owner[j] != NONE
                    || (topo.label_of[j] == NONE
                        && b.ty[j] == Ty::VOID
                        && b.data[j][1] == NONE
                        && b.record(b.data[j][0]).is_empty()));
            if !declaration {
                after = m;
            }
        }
    }
    // Preserve the backend's paired-explicit-transfer guard. Conservatively
    // protect a decision with two arms that can leave their arm, including
    // nested explicit transfers; no payload-join layout is reordered.
    // Reuse this label bitmap for surviving uses after threading.
    let mut escape = vec![NONE; n];
    for &r in nest.preorder().iter().rev() {
        charge(1);
        let i = r as usize;
        let at = match b.tags[i] {
            Tag::Break | Tag::Continue => b.label_inst[b.data[i][0] as usize],
            Tag::Return | Tag::Unreachable => b.sub_root[topo.sub[i] as usize],
            _ => NONE,
        };
        if b.tags[i] == Tag::Break && topo.blk[i] != at {
            used[b.data[i][0] as usize] = true;
        }
        if at != NONE {
            escape[i] = escape[i].min(nest.entry(at));
        }
        let p = parent(i);
        if p != NONE {
            escape[p as usize] = escape[p as usize].min(escape[i]);
        }
    }
    let mut blocked = vec![false; n];
    for &r in nest.preorder() {
        charge(1);
        let i = r as usize;
        let p = parent(i);
        if p != NONE {
            blocked[i] |= blocked[p as usize];
        }
        let mut outgoing = 0;
        let mut arm = |a: u32| {
            charge(1);
            if a != NONE && escape[a as usize] < nest.entry(a) {
                outgoing += 1;
            }
        };
        if b.tags[i] == Tag::If {
            for &a in b.record(b.data[i][1]) {
                arm(a);
            }
        } else if matches!(b.tags[i], Tag::SwitchTag | Tag::SwitchInt)
            && let Some((&default, cases)) = b.record(b.data[i][1]).split_last()
        {
            for &[_, a] in cases.as_chunks::<2>().0 {
                arm(a);
            }
            arm(default);
        }
        if outgoing >= 2 {
            // Propagated through the existing preorder, without an ancestor
            // walk for each predecessor. The decision itself is no Break.
            blocked[i] = true;
        }
    }
    let scope = |i: usize| {
        b.tags[i] == Tag::Scope
            && b.ty[i] == Ty::VOID
            && b.record(b.data[i][1]).is_empty()
            && b.tags[b.data[i][0] as usize] == Tag::Block
            && b.ty[b.data[i][0] as usize] == Ty::VOID
            && b.data[b.data[i][0] as usize][1] == NONE
    };
    let mut continuation = vec![NONE; n];
    // Parents precede children. Falling out through enclosing void scopes
    // exits them; it never enters/skips a different future scope.
    for &r in nest.preorder() {
        charge(1);
        let i = r as usize;
        if !scope(i) || blocked[i] {
            continue;
        }
        let target = if following[i] == NONE {
            let p = topo.blk[i];
            if p == NONE || b.data[p as usize][1] != NONE {
                None
            } else {
                let owner = topo.owner[p as usize];
                (owner != NONE && scope(owner as usize))
                    .then(|| continuation[owner as usize])
                    .filter(|&x| x != NONE)
            }
        } else {
            let j = following[i] as usize;
            (b.tags[j] == Tag::Break && b.data[j][1] == NONE).then_some(b.data[j][0])
        };
        let Some(target) = target else { continue };
        let Some(&to) = b.label_inst.get(target as usize) else {
            continue;
        };
        let block = b.data[i][0];
        if to != NONE
            && b.tags[to as usize] == Tag::Block
            && b.ty[to as usize] == Ty::VOID
            && b.data[to as usize][1] == NONE
            && topo.sub[to as usize] == topo.sub[i]
            && nest.entry(to) < nest.entry(block)
            && nest.entry(block) <= nest.exit(to)
        {
            continuation[i] = target;
        }
    }
    let mut route: Vec<u32> = (0..b.label_inst.len()).map(u32_of).collect();
    for (l, &block) in b.label_inst.iter().enumerate() {
        charge(1);
        if block == NONE {
            continue;
        }
        let owner = topo.owner[block as usize];
        if owner != NONE && scope(owner as usize) && continuation[owner as usize] != NONE {
            route[l] = continuation[owner as usize];
        }
    }
    // The forest is immutable and each nontrivial path is compressed once;
    // later fan-in finds traverse at most the already-resolved root edge.
    for l in 0..route.len() {
        find(&mut route, u32_of(l));
    }
    let mut changed = false;
    for i in 0..n {
        charge(1);
        if b.tags[i] == Tag::Break && b.data[i][1] == NONE && !blocked[i] {
            let from = b.data[i][0];
            // A lone local exit already falls through. With other
            // incoming edges, thread the entire join together so the
            // local edge does not keep an otherwise dead label alive.
            if !used[from as usize]
                && following[i] == NONE
                && topo.blk[i] == b.label_inst[from as usize]
            {
                continue;
            }
            let to = find(&mut route, from);
            if from != to {
                b.data[i][0] = to;
                changed = true;
            }
        }
    }
    changed
}

// Folding or DCE can remove the last edge even without a redirect.
// Loop labels also name implicit backedges. Keep those and every scope.
// cost: one census of both operand slots per row, one label scan and
// at most one linear compaction, reusing the forwarding bitmap.
fn clear_unused(b: &mut Body, used: &mut [bool]) -> bool {
    for i in 0..b.len() {
        charge(1);
        let (a, z) = b.tags[i].operands();
        for (op, word) in [a, z].into_iter().zip(b.data[i]) {
            if op == Op::Label && word != NONE {
                used[word as usize] = true;
            }
        }
    }
    let mut removed = false;
    for (l, target) in b.label_inst.iter_mut().enumerate() {
        charge(1);
        if !used[l] && *target != NONE && b.tags[*target as usize] == Tag::Block {
            removed = true;
            *target = NONE;
        }
    }
    if removed {
        hd_tir::own::compact_labels(b);
    }
    removed
}

fn find(parent: &mut [u32], mut at: u32) -> u32 {
    let mut root = at;
    while parent[root as usize] != root {
        charge(1);
        root = parent[root as usize];
    }
    while parent[at as usize] != at {
        charge(1);
        let following = parent[at as usize];
        parent[at as usize] = root;
        at = following;
    }
    root
}

#[inline]
fn charge(n: usize) {
    #[cfg(test)]
    WORK.with(|w| w.set(w.get() + n));
    #[cfg(not(test))]
    let _ = n;
}
#[cfg(test)]
thread_local! { static WORK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

#[cfg(test)]
mod tests {
    use super::*;
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_tir::ir::{
        BodyKind, Callee, Coercion, Providers, ReadMode, Ref, TirBuilder, local_flags,
    };
    const AT: NodeIdx = NodeIdx::NONE;

    #[derive(Clone, Copy)]
    enum Barrier {
        None,
        Call,
        Suite,
        Value,
        Coerce,
        LoanClose,
    }

    fn chain(depth: usize, width: usize, barrier: Barrier) -> (Body, u32) {
        let mut b = TirBuilder::new(DefId::from_raw(92), BodyKind::Fn);
        let root = b.open_block();
        let input = b.local(Ty::I32, Symbol::NONE, local_flags::PARAM, AT);
        let ty = if matches!(barrier, Barrier::Value) {
            Ty::I32
        } else {
            Ty::VOID
        };
        let zero = b.const_value(Ty::I32, 0);
        let loan = if matches!(barrier, Barrier::LoanClose) {
            let local = b.local(Ty::I32, Symbol::NONE, 0, AT);
            b.set(local, zero, AT);
            let ty = hd_types::InternPool::new().reference(Ty::I32, true, false);
            let value = b.emit(
                Tag::Ref,
                hd_tir::ir::place::BARE_LOCAL | local.raw(),
                hd_tir::ir::ref_word::LOCAL | hd_tir::ir::ref_word::MUT,
                ty,
                AT,
            );
            Some(b.emit(Tag::LoanBegin, value.0, 0, Ty::VOID, AT))
        } else {
            None
        };
        let mut marks = Vec::new();
        for _ in 0..=depth {
            let label = u32_of(b.body().label_inst.len());
            b.body_mut().label_inst.push(NONE);
            let scope = b.open_scope();
            let block = b.open_block();
            marks.push((label, scope, block));
        }
        let inner = marks.last().unwrap().0;
        if matches!(barrier, Barrier::Suite) {
            let suite = b.open_block();
            b.call(
                &Callee::Item {
                    def: DefId::from_raw(9002),
                    targs: hd_types::TyList::EMPTY,
                },
                &[],
                Providers::None,
                Ty::VOID,
                AT,
            );
            let suite = b.close_block(suite, None, Ty::VOID, AT);
            b.defer(suite, AT);
        }
        for k in 0..width {
            let branch = if k + 1 < width {
                let value = b.get(input, ReadMode::Copy, Ty::I32, AT);
                let constant = b.const_value(Ty::I32, k as u64);
                let cond = b.prim(
                    hd_tir::ir::PrimOp::Eq as u32,
                    &[value, constant],
                    Ty::BOOL,
                    AT,
                );
                Some((cond, b.open_block()))
            } else {
                None
            };
            b.emit(
                Tag::Break,
                inner,
                if ty == Ty::VOID { NONE } else { zero.0 },
                Ty::NEVER,
                AT,
            );
            if let Some((cond, arm)) = branch {
                let arm = b.close_block(arm, None, Ty::NEVER, AT);
                let arms = b.refs_record(&[arm, Ref(NONE)]);
                b.emit(Tag::If, cond.0, arms, Ty::VOID, AT);
            }
        }
        let outer = marks[0].0;
        for k in (0..marks.len()).rev() {
            let (label, scope, block) = marks.pop().unwrap();
            let block = b.close_block(block, None, ty, AT);
            b.body_mut().label_inst[label as usize] = block.0;
            let value = b.close_scope(scope, block, ty, AT);
            if k > 0 {
                if matches!(barrier, Barrier::Call) {
                    b.call(
                        &Callee::Item {
                            def: DefId::from_raw(9003),
                            targs: hd_types::TyList::EMPTY,
                        },
                        &[],
                        Providers::None,
                        Ty::VOID,
                        AT,
                    );
                } else if matches!(barrier, Barrier::LoanClose) {
                    b.emit(Tag::LoanClose, loan.unwrap().0, NONE, Ty::VOID, AT);
                } else if matches!(barrier, Barrier::Coerce) {
                    b.coerce(Coercion::Identity, NONE, zero, Ty::I32, AT);
                }
                let parent = marks.last().unwrap().0;
                b.emit(
                    Tag::Break,
                    parent,
                    if ty == Ty::VOID { NONE } else { value.0 },
                    Ty::NEVER,
                    AT,
                );
            }
        }
        b.call(
            &Callee::Item {
                def: DefId::from_raw(9001),
                targs: hd_types::TyList::EMPTY,
            },
            &[],
            Providers::None,
            Ty::VOID,
            AT,
        );
        let outer_block = b.body().label_inst[outer as usize];
        let root = b.close_block(root, None, Ty::VOID, AT);
        (
            b.finish(root, &[]).expect("checked void forwarding chain"),
            outer_block,
        )
    }

    #[test]
    fn abandoned_labels_compact_linearly_without_redirects() -> Result<(), String> {
        for size in [100, 1000] {
            for live in [false, true] {
                let mut b = TirBuilder::new(DefId::from_raw(92), BodyKind::Fn);
                let root = b.open_block();
                for _ in 0..size {
                    let scope = b.open_scope();
                    let block = b.open_block();
                    let block = b.close_block(block, None, Ty::VOID, AT);
                    b.body_mut().label_inst.push(block.0);
                    b.close_scope(scope, block, Ty::VOID, AT);
                }
                let mut kept = Vec::new();
                if live {
                    let scope = b.open_scope();
                    let block = b.open_block();
                    b.emit(Tag::Break, u32_of(size), NONE, Ty::NEVER, AT);
                    let block = b.close_block(block, None, Ty::VOID, AT);
                    b.body_mut().label_inst.push(block.0);
                    kept.push(block.0);
                    b.close_scope(scope, block, Ty::VOID, AT);
                }
                let mark = b.open_loop();
                let block = b.open_block();
                let block = b.close_block(block, None, Ty::VOID, AT);
                kept.push(b.close_loop(mark, block, Ty::VOID, AT).0);
                let root = b.close_block(root, None, Ty::VOID, AT);
                let mut body = b.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
                let tags = body.tags.clone();
                WORK.with(|w| w.set(0));
                assert!(run(&mut body, hd_base::WasmTarget::Wasm32)?);
                let work = WORK.with(std::cell::Cell::get);
                assert!((body.len() + size..128 * body.len()).contains(&work));
                assert_eq!(body.tags, tags);
                assert_eq!(body.label_inst, kept);
                if live {
                    let row = body
                        .tags
                        .iter()
                        .position(|&t| t == Tag::Break)
                        .ok_or("lost break")?;
                    assert_eq!(body.data[row][0], 0);
                }
                assert!(!run(&mut body, hd_base::WasmTarget::Wasm32)?);
            }
        }
        Ok(())
    }

    #[test]
    fn direct_scope_exits_keep_their_fallthrough() {
        let (mut body, _) = chain(3, 1, Barrier::None);
        let data = body.data.clone();
        let labels = body.label_inst.clone();
        assert!(!run(&mut body, hd_base::WasmTarget::Wasm32).unwrap());
        assert_eq!(body.data, data);
        assert_eq!(body.label_inst, labels);
    }

    #[test]
    fn forwarding_chain_and_fan_in_have_linear_counted_work() {
        let mut previous = None;
        for size in [100, 1000] {
            let (mut body, outer) = chain(size, size, Barrier::None);
            let original_tags = body.tags.clone();
            let original_len = body.len();
            WORK.with(|w| w.set(0));
            assert!(run(&mut body, hd_base::WasmTarget::Wasm32).unwrap());
            let work = WORK.with(std::cell::Cell::get);
            assert!(work > 0 && work < 128 * original_len);
            if let Some(old) = previous {
                assert!(work <= 11 * old, "{old} -> {work}");
            }
            previous = Some(work);
            assert_eq!(body.tags, original_tags, "scope/drop boundaries remain");
            assert_eq!(body.len(), original_len);
            let topo = Topology::new(&body);
            let mut forwarded = 0;
            let mut direct = 0;
            for (i, tag) in body.tags.iter().enumerate() {
                if *tag == Tag::Break {
                    let target = body.label_inst[body.data[i][0] as usize];
                    if target == topo.blk[i] {
                        direct += 1;
                    } else {
                        assert_eq!(target, outer);
                        forwarded += 1;
                    }
                }
            }
            assert_eq!(direct, size);
            assert_eq!(forwarded, size);
            assert_eq!((0..body.len()).filter(|&i| body.tags[i] == Tag::Call && matches!(body.callee(i), Some(Callee::Item { def, .. }) if def == DefId::from_raw(9001))).count(), 1);
            assert!(
                !run(&mut body, hd_base::WasmTarget::Wasm32).unwrap(),
                "static routes reach their normal form in one run"
            );
        }
    }

    #[test]
    fn calls_suites_values_and_even_pure_operations_are_not_skipped() {
        for barrier in [
            Barrier::Call,
            Barrier::Suite,
            Barrier::Value,
            Barrier::Coerce,
            Barrier::LoanClose,
        ] {
            let (mut body, _) = chain(1, 3, barrier);
            let data = body.data.clone();
            let labels = body.label_inst.clone();
            assert!(!voids(&mut body));
            assert_eq!(body.data, data);
            assert_eq!(body.label_inst, labels);
        }
    }

    #[test]
    fn a_scope_without_a_forwarding_continuation_is_unchanged() {
        let (mut body, _) = chain(0, 2, Barrier::None);
        assert!(!run(&mut body, hd_base::WasmTarget::Wasm32).unwrap());
    }
}

#[cfg(test)]
mod diamond_tests {
    use super::*;
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_tir::ir::{BodyKind, ReadMode, TirBuilder, local_flags};

    #[test]
    fn paired_explicit_transfers_keep_their_original_join_order() {
        let at = NodeIdx::NONE;
        let mut b = TirBuilder::new(DefId::from_raw(93), BodyKind::Fn);
        let root = b.open_block();
        let input = b.local(Ty::BOOL, Symbol::NONE, local_flags::PARAM, at);
        let condition = b.get(input, ReadMode::Copy, Ty::BOOL, at);
        let outer_label = u32_of(b.body().label_inst.len());
        b.body_mut().label_inst.push(NONE);
        let outer_scope = b.open_scope();
        let outer = b.open_block();
        let yes = b.open_block();
        let inner_label = u32_of(b.body().label_inst.len());
        b.body_mut().label_inst.push(NONE);
        let scope = b.open_scope();
        let inner = b.open_block();
        b.emit(Tag::Break, inner_label, NONE, Ty::NEVER, at);
        let inner = b.close_block(inner, None, Ty::VOID, at);
        b.body_mut().label_inst[inner_label as usize] = inner.0;
        b.close_scope(scope, inner, Ty::VOID, at);
        b.emit(Tag::Break, outer_label, NONE, Ty::NEVER, at);
        let yes = b.close_block(yes, None, Ty::NEVER, at);
        let no = b.open_block();
        b.emit(Tag::Break, outer_label, NONE, Ty::NEVER, at);
        let no = b.close_block(no, None, Ty::NEVER, at);
        let arms = b.refs_record(&[yes, no]);
        b.emit(Tag::If, condition.0, arms, Ty::NEVER, at);
        let outer = b.close_block(outer, None, Ty::VOID, at);
        b.body_mut().label_inst[outer_label as usize] = outer.0;
        b.close_scope(outer_scope, outer, Ty::VOID, at);
        let root = b.close_block(root, None, Ty::VOID, at);
        let mut body = b.finish(root, &[]).expect("paired transfers");
        let data = body.data.clone();
        let labels = body.label_inst.clone();
        assert!(!run(&mut body, hd_base::WasmTarget::Wasm32).unwrap());
        assert_eq!(body.data, data);
        assert_eq!(body.label_inst, labels);
    }
}
