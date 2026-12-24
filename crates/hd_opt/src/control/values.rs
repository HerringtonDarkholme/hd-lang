//! Closed constant-return trees become value trees, without speculation.
//!
//! LLVM `SimplifyCFG`'s return merging / `FoldTwoEntryPHINode`. Unlike a
//! speculative select, the same If/Match arms and their effects still run.
//! Each region is committed only at the scope owning its common exit.

use hd_mono::defaults::Value;
use hd_tir::ir::{Body, Coercion, NONE, Nest, Phase, Ref, Tag, Topology, u32_of};
#[path = "contexts.rs"]
mod contexts;
use hd_types::Ty;

pub(super) fn run(b: &mut Body, t: hd_base::WasmTarget) -> Result<bool, String> {
    if b.phase != Phase::Checked
        || !b.exit_drops.is_empty()
        || !b.storage.is_empty()
        || !b.cancel.is_empty()
        || !b.exit_tree.is_empty()
        || !b.exits.is_empty()
        || !b.exit_empty.is_empty()
        || !b.tags.contains(&Tag::Break)
    {
        return Ok(false);
    }
    let n = b.len();
    let topo = Topology::new(b);
    let nest = Nest::new(b, &topo);
    let mut eligible = vec![false; b.label_inst.len()];
    let mut exits = vec![0u32; b.label_inst.len()];
    for (l, &block) in b.label_inst.iter().enumerate() {
        super::charge(1);
        if block == NONE {
            continue;
        }
        let i = block as usize;
        let scope = topo.owner[i];
        eligible[l] = !matches!(b.ty[i], Ty::VOID | Ty::NEVER | Ty::POISON)
            && scope != NONE
            && b.tags[scope as usize] == Tag::Scope
            && b.ty[scope as usize] == b.ty[i]
            && b.record(b.data[scope as usize][1]).is_empty();
    }
    if !eligible.iter().any(|&yes| yes) {
        return Ok(false);
    }
    // One SCCP lattice; no per-edge value query or second constant analysis.
    let known = hd_mono::defaults::known_values(b, t);
    let value = |w: u32| {
        if w == NONE {
            None
        } else if let Some(r) = Ref(w).as_inst() {
            known[r.0 as usize]
        } else {
            b.consts
                .get((w & !Ref::CONST_BIT) as usize)
                .map(|c| Value::Scalar(c.1))
        }
    };
    for (l, &block) in b.label_inst.iter().enumerate() {
        super::charge(1);
        if eligible[l]
            && b.data[block as usize][1] != NONE
            && value(b.data[block as usize][1]).is_none()
        {
            eligible[l] = false;
        }
    }
    for i in 0..n {
        super::charge(1);
        if matches!(b.tags[i], Tag::Break | Tag::Continue) {
            let l = b.data[i][0] as usize;
            exits[l] += 1;
            if b.tags[i] == Tag::Continue {
                eligible[l] = false;
                continue;
            }
            let target = b.label_inst[l];
            if target == NONE
                || b.value_ty(b.data[i][1]) != Some(b.ty[target as usize])
                || value(b.data[i][1]).is_none()
            {
                eligible[l] = false;
            }
        }
    }
    let context = contexts::compute(b, &topo, &nest, &known, &eligible);
    let mut escape = vec![NONE; n];
    for &r in nest.preorder().iter().rev() {
        super::charge(1);
        let i = r as usize;
        let target = match b.tags[i] {
            Tag::Break | Tag::Continue => b.label_inst[b.data[i][0] as usize],
            Tag::Return | Tag::Unreachable => b.sub_root[topo.sub[i] as usize],
            _ => NONE,
        };
        if target != NONE {
            escape[i] = escape[i].min(nest.entry(target));
        }
        let parent = if b.tags[i] == Tag::Block {
            if topo.is_root[i] { NONE } else { topo.owner[i] }
        } else {
            topo.blk[i]
        };
        if parent != NONE {
            escape[parent as usize] = escape[parent as usize].min(escape[i]);
        }
    }
    let declaration = |m: u32| {
        let i = m as usize;
        b.tags[i] == Tag::Block
            && (topo.owner[i] != NONE
                || (topo.label_of[i] == NONE
                    && b.data[i][1] == NONE
                    && b.record(b.data[i][0]).is_empty()))
    };
    let compatible = |i: usize, root: u32| {
        matches!(b.ty[i], Ty::VOID | Ty::NEVER)
            || b.ty[i] == b.ty[b.label_inst[root as usize] as usize]
    };
    let mut flow = vec![NONE; n];
    let mut tail = vec![NONE; n];
    let mut chosen = vec![NONE; n];
    let mut missing = vec![NONE; n];
    let mut candidates = vec![false; b.label_inst.len()];
    for &r in nest.preorder().iter().rev() {
        super::charge(1);
        let i = r as usize;
        match b.tags[i] {
            Tag::Break => {
                let l = b.data[i][0] as usize;
                if eligible[l] {
                    flow[i] = u32_of(l);
                    tail[i] = b.data[i][1];
                } else if b.data[i][1] == NONE && context.aliases[l].known() {
                    flow[i] = context.aliases[l].root;
                    tail[i] = context.aliases[l].word;
                }
            }
            Tag::Block => {
                let members = b.record(b.data[i][0]);
                let last = members.iter().rposition(|&m| !declaration(m));
                let mut clear = true;
                for (pos, &m) in members.iter().enumerate() {
                    super::charge(1);
                    if declaration(m) {
                        continue;
                    }
                    let root = flow[m as usize];
                    if clear
                        && root != NONE
                        && compatible(i, root)
                        && ((Some(pos) == last && b.data[i][1] == NONE)
                            || context.after[m as usize].root == root)
                    {
                        flow[i] = root;
                        tail[i] = m;
                        chosen[i] = u32_of(pos);
                        break;
                    }
                    clear &= escape[m as usize] >= nest.entry(m);
                }
                if flow[i] != NONE {
                    continue;
                }
                if !clear {
                    continue;
                }
                let own = topo.label_of[i];
                if b.data[i][1] != NONE && own != NONE && eligible[own as usize] {
                    flow[i] = own;
                    tail[i] = b.data[i][1];
                } else if b.data[i][1] == NONE
                    && context.fall[i].known()
                    && compatible(i, context.fall[i].root)
                {
                    flow[i] = context.fall[i].root;
                    tail[i] = context.fall[i].word;
                }
            }
            Tag::Scope if b.record(b.data[i][1]).is_empty() => {
                let block = b.data[i][0] as usize;
                let root = flow[block];
                if root == NONE {
                    continue;
                }
                if topo.label_of[block] == root {
                    candidates[root as usize] = true;
                } else if compatible(i, root) {
                    flow[i] = root;
                }
            }
            Tag::If | Tag::Match => {
                let blocks = b.record(b.data[i][1]);
                let arms = if b.tags[i] == Tag::Match {
                    let Some((&decision, arms)) = blocks.split_first() else {
                        continue;
                    };
                    if escape[decision as usize] < nest.entry(decision) {
                        continue;
                    }
                    arms
                } else {
                    blocks
                };
                if arms.is_empty() {
                    continue;
                }
                let root = arms
                    .iter()
                    .find_map(|&a| {
                        (a != NONE && flow[a as usize] != NONE).then(|| flow[a as usize])
                    })
                    .unwrap_or(context.after[i].root);
                if root == NONE || !compatible(i, root) {
                    continue;
                }
                let all = arms.iter().all(|&a| {
                    super::charge(1);
                    if a == NONE {
                        b.tags[i] == Tag::If && context.after[i].root == root
                    } else {
                        flow[a as usize] == root
                    }
                });
                if all {
                    flow[i] = root;
                    if arms.contains(&NONE) {
                        missing[i] = context.after[i].word;
                    }
                }
            }
            // An ordinary operation does not establish a return tree.
            _ => flow[i] = NONE,
        }
    }
    // Adopt only each sealed value tree, not unrelated context-bearing
    // computations in its prefix. Trees stop at another typed join.
    let mut adopt = vec![NONE; n];
    let mut valid = candidates;
    // A single return without a decision is not a merge. Keep it
    // intact for the caller's constant propagation instead of adding
    // an identity conversion and retyping its enclosing scopes.
    let mut branched = vec![false; valid.len()];
    let mut work = Vec::new();
    for (l, &yes) in valid.iter().enumerate() {
        if yes {
            work.push((b.label_inst[l], u32_of(l)));
        }
    }
    while let Some((r, root)) = work.pop() {
        super::charge(1);
        let i = r as usize;
        if adopt[i] != NONE {
            if adopt[i] != root {
                valid[adopt[i] as usize] = false;
                valid[root as usize] = false;
            }
            continue;
        }
        adopt[i] = root;
        match b.tags[i] {
            Tag::Block => {
                let start = chosen[i];
                if start != NONE {
                    for &m in &b.record(b.data[i][0])[start as usize..] {
                        super::charge(1);
                        if !declaration(m) && flow[m as usize] == root {
                            work.push((m, root));
                        }
                    }
                }
            }
            Tag::Scope => work.push((b.data[i][0], root)),
            Tag::If | Tag::Match => {
                branched[root as usize] = true;
                let blocks = b.record(b.data[i][1]);
                let offset = usize::from(b.tags[i] == Tag::Match);
                for &a in &blocks[offset..] {
                    super::charge(1);
                    if a != NONE {
                        work.push((a, root));
                    }
                }
            }
            Tag::Break => {}
            _ => return Err("return merge adopted a non-control node".into()),
        }
    }
    let mut converted = vec![0u32; b.label_inst.len()];
    for i in 0..n {
        super::charge(1);
        if adopt[i] != NONE && b.tags[i] == Tag::Break {
            let label = b.data[i][0] as usize;
            let block = b.label_inst[label];
            // Credit only the same adopted tree. Its validity gates both
            // this edge's conversion and the target label's erasure.
            if block != NONE && adopt[block as usize] == adopt[i] {
                converted[label] += 1;
            }
        }
    }
    for (l, &block) in b.label_inst.iter().enumerate() {
        super::charge(1);
        if block != NONE && adopt[block as usize] != NONE && converted[l] != exits[l] {
            valid[adopt[block as usize] as usize] = false;
        }
    }
    for (ok, has_decision) in valid.iter_mut().zip(branched) {
        super::charge(1);
        *ok &= has_decision;
    }
    if !valid.iter().any(|&v| v) {
        return Ok(false);
    }
    let identity = b.push_record(&[Coercion::Identity as u32, NONE]);
    let empty = b.push_record(&[]);
    let mut inserts = Vec::new();
    for i in 0..n {
        super::charge(1);
        let root = adopt[i];
        if root == NONE || !valid[root as usize] {
            continue;
        }
        let ty = b.ty[b.label_inst[root as usize] as usize];
        match b.tags[i] {
            Tag::Break => {
                b.tags[i] = Tag::Coerce;
                b.data[i] = [tail[i], identity];
            }
            Tag::Block => b.data[i][1] = tail[i],
            Tag::If if missing[i] != NONE => {
                let new = u32_of(n + inserts.len());
                inserts.push(hd_tir::own::BatchInsert {
                    block: topo.blk[i],
                    pos: topo.pos[i],
                    tag: Tag::Block,
                    data: [empty, missing[i]],
                    ty,
                    syn: b.syn[i],
                });
                let mut arms = b.record(b.data[i][1]).to_vec();
                for a in &mut arms {
                    if *a == NONE {
                        *a = new;
                    }
                }
                b.data[i][1] = b.push_record(&arms);
            }
            Tag::Scope | Tag::If | Tag::Match => {}
            _ => return Err("return merge changed a non-control node".into()),
        }
        b.ty[i] = ty;
    }
    // Every edge to a retyped block was adopted, including void aliases.
    for block in &mut b.label_inst {
        if *block != NONE
            && adopt[*block as usize] != NONE
            && valid[adopt[*block as usize] as usize]
        {
            *block = NONE;
        }
    }
    if !inserts.is_empty() {
        hd_tir::own::insert_batch(b, &topo, &inserts)?;
    }
    hd_tir::own::compact_labels(b);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hd_base::SliceSort as _;
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_tir::ir::{BodyKind, Callee, Providers, ReadMode, TirBuilder, local_flags};

    #[derive(Clone, Copy)]
    enum Case {
        Closed,
        Unknown,
        Partial,
        Implicit,
        EffectAfter,
        Suite,
        PrefixExit,
    }

    fn diamond(depth: usize, case: Case) -> (Body, u32) {
        let at = NodeIdx::NONE;
        let mut b = TirBuilder::new(DefId::from_raw(94), BodyKind::Fn);
        let root = b.open_block();
        let input = b.local(Ty::BOOL, Symbol::NONE, local_flags::PARAM, at);
        let cond = b.get(input, ReadMode::Copy, Ty::BOOL, at);
        let unknown = b.local(Ty::I32, Symbol::NONE, local_flags::PARAM, at);
        let unknown = b.get(unknown, ReadMode::Copy, Ty::I32, at);
        let yes = b.const_value(Ty::I32, u64::MAX - 6);
        let no = b.const_value(Ty::I32, 9);
        let label = u32_of(b.body().label_inst.len());
        b.body_mut().label_inst.push(NONE);
        let scope = b.open_scope();
        let block = b.open_block();
        if matches!(case, Case::Suite) {
            let suite = b.open_block();
            b.call(
                &Callee::Item {
                    def: DefId::from_raw(9100),
                    targs: hd_types::TyList::EMPTY,
                },
                &[],
                Providers::None,
                Ty::VOID,
                at,
            );
            let suite = b.close_block(suite, None, Ty::VOID, at);
            b.defer(suite, at);
        }
        if matches!(case, Case::PrefixExit) {
            let arm = b.open_block();
            b.emit(Tag::Break, label, yes.0, Ty::NEVER, at);
            let arm = b.close_block(arm, None, Ty::NEVER, at);
            let arms = b.refs_record(&[arm, Ref(NONE)]);
            b.emit(Tag::If, cond.0, arms, Ty::VOID, at);
        }
        let mut wrappers = Vec::new();
        for _ in 0..depth {
            wrappers.push((b.open_scope(), b.open_block()));
        }
        let a = b.open_block();
        b.call(
            &Callee::Item {
                def: DefId::from_raw(9101),
                targs: hd_types::TyList::EMPTY,
            },
            &[],
            Providers::None,
            Ty::VOID,
            at,
        );
        b.emit(Tag::Break, label, yes.0, Ty::NEVER, at);
        let a = b.close_block(a, None, Ty::NEVER, at);
        let z = if matches!(case, Case::Implicit) {
            Ref(NONE)
        } else {
            let z = b.open_block();
            b.call(
                &Callee::Item {
                    def: DefId::from_raw(9102),
                    targs: hd_types::TyList::EMPTY,
                },
                &[],
                Providers::None,
                Ty::VOID,
                at,
            );
            if !matches!(case, Case::Partial | Case::Implicit | Case::EffectAfter) {
                b.emit(
                    Tag::Break,
                    label,
                    if matches!(case, Case::Unknown) {
                        unknown.0
                    } else {
                        no.0
                    },
                    Ty::NEVER,
                    at,
                );
            }
            b.close_block(
                z,
                None,
                if matches!(case, Case::Partial | Case::Implicit | Case::EffectAfter) {
                    Ty::VOID
                } else {
                    Ty::NEVER
                },
                at,
            )
        };
        let arms = b.refs_record(&[a, z]);
        let decision = b.emit(
            Tag::If,
            cond.0,
            arms,
            if matches!(case, Case::Partial | Case::Implicit | Case::EffectAfter) {
                Ty::VOID
            } else {
                Ty::NEVER
            },
            at,
        );
        for (s, k) in wrappers.into_iter().rev() {
            let ty = if matches!(case, Case::Partial | Case::Implicit | Case::EffectAfter) {
                Ty::VOID
            } else {
                Ty::NEVER
            };
            let k = b.close_block(k, None, ty, at);
            b.close_scope(s, k, ty, at);
        }
        if matches!(case, Case::EffectAfter) {
            b.call(
                &Callee::Item {
                    def: DefId::from_raw(9104),
                    targs: hd_types::TyList::EMPTY,
                },
                &[],
                Providers::None,
                Ty::VOID,
                at,
            );
        }
        if matches!(case, Case::Partial | Case::Implicit | Case::EffectAfter) {
            b.emit(Tag::Break, label, no.0, Ty::NEVER, at);
        }
        let block = b.close_block(block, None, Ty::I32, at);
        b.body_mut().label_inst[label as usize] = block.0;
        let result = b.close_scope(scope, block, Ty::I32, at);
        let root = b.close_block(root, Some(result), Ty::I32, at);
        (b.finish(root, &[]).expect("closed return tree"), decision.0)
    }

    #[test]
    fn a_single_literal_exit_has_no_join_to_merge() {
        let at = NodeIdx::NONE;
        let mut b = TirBuilder::new(DefId::from_raw(94), BodyKind::Fn);
        let root = b.open_block();
        let label = u32_of(b.body().label_inst.len());
        b.body_mut().label_inst.push(NONE);
        let scope = b.open_scope();
        let block = b.open_block();
        let value = b.const_value(Ty::I32, 7);
        b.emit(Tag::Break, label, value.0, Ty::NEVER, at);
        let block = b.close_block(block, None, Ty::I32, at);
        b.body_mut().label_inst[label as usize] = block.0;
        let result = b.close_scope(scope, block, Ty::I32, at);
        let root = b.close_block(root, Some(result), Ty::I32, at);
        let mut body = b.finish(root, &[]).expect("single literal exit");
        let tags = body.tags.clone();
        assert!(!run(&mut body, hd_base::WasmTarget::Wasm32).unwrap());
        assert_eq!(body.tags, tags);
    }

    #[test]
    fn constants_merge_without_moving_or_speculating_either_effect() {
        let (mut body, decision) = diamond(4, Case::Closed);
        let calls: Vec<_> = (0..body.len())
            .filter(|&i| body.tags[i] == Tag::Call)
            .map(|i| (i, body.data[i]))
            .collect();
        assert!(run(&mut body, hd_base::WasmTarget::Wasm32).unwrap());
        assert_eq!(body.ty[decision as usize], Ty::I32);
        assert!(!body.tags.contains(&Tag::Break));
        assert!(body.label_inst.is_empty());
        for (i, data) in calls {
            assert_eq!(body.tags[i], Tag::Call);
            assert_eq!(body.data[i], data);
        }
        let mut constants: Vec<_> = body
            .tags
            .iter()
            .enumerate()
            .filter(|(_, t)| **t == Tag::Coerce)
            .map(|(i, _)| body.consts[(body.data[i][0] & !Ref::CONST_BIT) as usize])
            .collect();
        constants.sort_stable_by_key(|x| x.1);
        assert_eq!(constants, vec![(Ty::I32, 9), (Ty::I32, u64::MAX - 6)]);
        assert!(!run(&mut body, hd_base::WasmTarget::Wasm32).unwrap());
    }

    #[test]
    fn unknown_exit_partial_fallthrough_suites_and_earlier_exits_stay() {
        for case in [
            Case::Unknown,
            Case::EffectAfter,
            Case::Suite,
            Case::PrefixExit,
        ] {
            let (mut body, _) = diamond(2, case);
            let tags = body.tags.clone();
            let data = body.data.clone();
            let labels = body.label_inst.clone();
            assert!(!run(&mut body, hd_base::WasmTarget::Wasm32).unwrap());
            assert_eq!(body.tags, tags);
            assert_eq!(body.data, data);
            assert_eq!(body.label_inst, labels);
        }
    }

    #[test]
    fn partial_and_implicit_fallthrough_merge_only_literal_continuations() {
        for case in [Case::Partial, Case::Implicit] {
            let (mut body, _) = diamond(4, case);
            let calls: Vec<_> = body
                .tags
                .iter()
                .enumerate()
                .filter(|(_, t)| **t == Tag::Call)
                .map(|(i, _)| body.data[i])
                .collect();
            assert!(run(&mut body, hd_base::WasmTarget::Wasm32).unwrap());
            assert!(!body.tags.contains(&Tag::Break));
            let after: Vec<_> = body
                .tags
                .iter()
                .enumerate()
                .filter(|(_, t)| **t == Tag::Call)
                .map(|(i, _)| body.data[i])
                .collect();
            assert_eq!(
                calls, after,
                "selected calls are neither copied nor removed"
            );
            assert!(body.label_inst.is_empty());
            assert!(!run(&mut body, hd_base::WasmTarget::Wasm32).unwrap());
        }
    }

    #[test]
    fn deep_constant_return_wrappers_have_linear_counted_work() {
        let mut previous = None;
        for depth in [100, 1000] {
            let (mut body, _) = diamond(depth, Case::Closed);
            super::super::WORK.with(|w| w.set(0));
            assert!(run(&mut body, hd_base::WasmTarget::Wasm32).unwrap());
            let work = super::super::WORK.with(std::cell::Cell::get);
            assert!(work < 64 * body.len());
            if let Some(old) = previous {
                assert!(work <= 11 * old, "{old} -> {work}");
            }
            previous = Some(work);
        }
    }
}

#[cfg(test)]
mod wide_tests {
    use super::*;
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_tir::ir::{BodyKind, Callee, Providers, ReadMode, TirBuilder, local_flags};
    use hd_types::Prim;

    fn wide(width: usize) -> Body {
        wide_case(width, false, false)
    }

    fn wide_case(width: usize, fallthrough: bool, effect_after: bool) -> Body {
        let at = NodeIdx::NONE;
        let mut b = TirBuilder::new(DefId::from_raw(95), BodyKind::Fn);
        let root = b.open_block();
        let input = b.local(Ty::prim(Prim::Usize), Symbol::NONE, local_flags::PARAM, at);
        let subject = b.get(input, ReadMode::Copy, Ty::prim(Prim::Usize), at);
        let label = u32_of(b.body().label_inst.len());
        b.body_mut().label_inst.push(NONE);
        let scope = b.open_scope();
        let block = b.open_block();
        let mut arms = Vec::new();
        for k in 0..width {
            let arm = b.open_block();
            b.call(
                &Callee::Item {
                    def: DefId::from_raw(9103),
                    targs: hd_types::TyList::EMPTY,
                },
                &[],
                Providers::None,
                Ty::VOID,
                at,
            );
            let value = b.const_value(Ty::I32, k as u64);
            let falls = fallthrough && k % 2 == 1;
            if !falls {
                b.emit(Tag::Break, label, value.0, Ty::NEVER, at);
            }
            arms.push(b.close_block(arm, None, if falls { Ty::VOID } else { Ty::NEVER }, at));
        }
        let decision = b.open_block();
        let mut cases = Vec::new();
        let mut fallback = NONE;
        for k in 0..width {
            let leaf = b.open_block();
            b.emit(Tag::ToArm, hd_tir::ir::u32_of(k), NONE, Ty::NEVER, at);
            let leaf = b.close_block(leaf, None, Ty::NEVER, at);
            if k + 1 == width {
                fallback = leaf.0;
            } else {
                cases.extend([hd_tir::ir::u32_of(k), leaf.0]);
            }
        }
        cases.push(fallback);
        let cases = b.body_mut().push_record(&cases);
        b.emit(Tag::SwitchInt, subject.0, cases, Ty::NEVER, at);
        let decision = b.close_block(decision, None, Ty::NEVER, at);
        let mut blocks = vec![decision];
        blocks.extend(arms);
        let blocks = b.refs_record(&blocks);
        b.emit(
            Tag::Match,
            subject.0,
            blocks,
            if fallthrough { Ty::VOID } else { Ty::NEVER },
            at,
        );
        if fallthrough {
            if effect_after {
                b.call(
                    &Callee::Item {
                        def: DefId::from_raw(9104),
                        targs: hd_types::TyList::EMPTY,
                    },
                    &[],
                    Providers::None,
                    Ty::VOID,
                    at,
                );
            }
            let fallback = b.const_value(Ty::I32, (width + 1) as u64);
            b.emit(Tag::Break, label, fallback.0, Ty::NEVER, at);
        }
        let block = b.close_block(block, None, Ty::I32, at);
        b.body_mut().label_inst[label as usize] = block.0;
        let result = b.close_scope(scope, block, Ty::I32, at);
        let root = b.close_block(root, Some(result), Ty::I32, at);
        b.finish(root, &[]).expect("wide integer match")
    }

    #[test]
    fn wide_constant_returns_are_counted_once_and_keep_every_arm_effect() {
        let mut previous = None;
        for width in [100, 1000] {
            let mut body = wide(width);
            let count = body.len();
            super::super::WORK.with(|w| w.set(0));
            assert!(run(&mut body, hd_base::WasmTarget::Wasm32).unwrap());
            let work = super::super::WORK.with(std::cell::Cell::get);
            assert!(work < 64 * count);
            if let Some(old) = previous {
                assert!(work <= 11 * old, "{old} -> {work}");
            }
            previous = Some(work);
            assert_eq!(body.tags.iter().filter(|&&t| t == Tag::Call).count(), width);
            assert!(!body.tags.contains(&Tag::Break));
            assert_eq!(body.len(), count);
        }
    }
    #[test]
    fn thousand_fallthrough_arms_share_a_constant_continuation_linearly() {
        let mut previous = None;
        for width in [100, 1000] {
            let mut body = wide_case(width, true, false);
            let n = body.len();
            super::super::WORK.with(|w| w.set(0));
            assert!(run(&mut body, hd_base::WasmTarget::Wasm32).unwrap());
            let work = super::super::WORK.with(std::cell::Cell::get);
            assert!(work < 64 * n);
            if let Some(old) = previous {
                assert!(work <= 11 * old, "{old} -> {work}");
            }
            previous = Some(work);
            assert_eq!(body.tags.iter().filter(|&&t| t == Tag::Call).count(), width);
            assert!(!body.tags.contains(&Tag::Break));
        }
        let mut body = wide_case(100, true, true);
        let tags = body.tags.clone();
        let data = body.data.clone();
        assert!(!run(&mut body, hd_base::WasmTarget::Wasm32).unwrap());
        assert_eq!(body.tags, tags);
        assert_eq!(body.data, data, "an effectful continuation is not threaded");
    }
}

#[cfg(test)]
mod type_tests {
    use super::*;
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_tir::ir::{BodyKind, ReadMode, TirBuilder, local_flags};
    use hd_types::Prim;

    #[test]
    fn narrow_signed_wide_float_nan_and_char_bits_are_preserved() {
        for (ty, left, right) in [
            (Ty::prim(Prim::I8), u64::MAX, 0x7f),
            (Ty::prim(Prim::U64), u64::MAX, 0x8000_0000_0000_0000),
            (
                Ty::prim(Prim::F64),
                (-0.0f64).to_bits(),
                0x7ff8_0000_0000_0017,
            ),
            (Ty::prim(Prim::Char), 0x0010_ffff, 0x41),
            (Ty::BOOL, 1, 0),
        ] {
            let at = NodeIdx::NONE;
            let mut b = TirBuilder::new(DefId::from_raw(96), BodyKind::Fn);
            let root = b.open_block();
            let input = b.local(Ty::BOOL, Symbol::NONE, local_flags::PARAM, at);
            let cond = b.get(input, ReadMode::Copy, Ty::BOOL, at);
            let label = u32_of(b.body().label_inst.len());
            b.body_mut().label_inst.push(NONE);
            let scope = b.open_scope();
            let block = b.open_block();
            let mut arms = Vec::new();
            for bits in [left, right] {
                let arm = b.open_block();
                let v = b.const_value(ty, bits);
                b.emit(Tag::Break, label, v.0, Ty::NEVER, at);
                arms.push(b.close_block(arm, None, Ty::NEVER, at));
            }
            let record = b.refs_record(&arms);
            b.emit(Tag::If, cond.0, record, Ty::NEVER, at);
            let block = b.close_block(block, None, ty, at);
            b.body_mut().label_inst[label as usize] = block.0;
            let result = b.close_scope(scope, block, ty, at);
            let root = b.close_block(root, Some(result), ty, at);
            let mut body = b.finish(root, &[]).expect("typed constant exits");
            let constants = body.consts.clone();
            assert!(run(&mut body, hd_base::WasmTarget::Wasm32).unwrap());
            assert_eq!(
                body.consts, constants,
                "existing literal entries are reused"
            );
            let got: Vec<_> = body
                .tags
                .iter()
                .enumerate()
                .filter(|(_, t)| **t == Tag::Coerce)
                .map(|(i, _)| body.consts[(body.data[i][0] & !Ref::CONST_BIT) as usize])
                .collect();
            assert_eq!(got, vec![(ty, left), (ty, right)]);
        }
    }
}

#[cfg(test)]
mod variant_tests {
    use super::*;
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_tir::ir::{BodyKind, ReadMode, TirBuilder, local_flags};
    use hd_types::{AdtId, InternPool, TyData, TyList};

    #[test]
    fn fieldless_variants_keep_the_original_constructor_and_transfer_operand() {
        let pool = InternPool::new();
        let ty = pool.intern_ty(&TyData::Adt(
            AdtId::Declared(DefId::from_raw(99)),
            TyList::EMPTY,
        ));
        let at = NodeIdx::NONE;
        let mut b = TirBuilder::new(DefId::from_raw(98), BodyKind::Fn);
        let root = b.open_block();
        let input = b.local(Ty::BOOL, Symbol::NONE, local_flags::PARAM, at);
        let cond = b.get(input, ReadMode::Copy, Ty::BOOL, at);
        let label = u32_of(b.body().label_inst.len());
        b.body_mut().label_inst.push(NONE);
        let scope = b.open_scope();
        let block = b.open_block();
        let mut arms = Vec::new();
        let mut values = Vec::new();
        for variant in [0, 1] {
            let arm = b.open_block();
            let fields = b.body_mut().push_record(&[]);
            let value = b.emit(Tag::NewVariant, variant, fields, ty, at);
            values.push(value.0);
            b.emit(Tag::Break, label, value.0, Ty::NEVER, at);
            arms.push(b.close_block(arm, None, Ty::NEVER, at));
        }
        let arms = b.refs_record(&arms);
        b.emit(Tag::If, cond.0, arms, Ty::NEVER, at);
        let block = b.close_block(block, None, ty, at);
        b.body_mut().label_inst[label as usize] = block.0;
        let result = b.close_scope(scope, block, ty, at);
        let root = b.close_block(root, Some(result), ty, at);
        let mut body = b.finish(root, &[]).expect("enum return tree");
        let before: Vec<_> = values.iter().map(|&i| (i, body.data[i as usize])).collect();
        assert!(run(&mut body, hd_base::WasmTarget::Wasm32).unwrap());
        for (i, data) in before {
            assert_eq!(body.tags[i as usize], Tag::NewVariant);
            assert_eq!(body.data[i as usize], data);
        }
        let operands: Vec<_> = body
            .tags
            .iter()
            .enumerate()
            .filter(|(_, t)| **t == Tag::Coerce)
            .map(|(i, _)| body.data[i][0])
            .collect();
        assert_eq!(
            operands, values,
            "no constructor is copied, recreated or speculated"
        );
    }
}

#[cfg(test)]
mod landing_tests {
    use super::*;
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_tir::ir::{BodyKind, Callee, Providers, ReadMode, TirBuilder, local_flags};

    fn landing(depth: usize, effect_after: bool) -> Body {
        let at = NodeIdx::NONE;
        let mut b = TirBuilder::new(DefId::from_raw(100), BodyKind::Fn);
        let root = b.open_block();
        let input = b.local(Ty::BOOL, Symbol::NONE, local_flags::PARAM, at);
        let cond = b.get(input, ReadMode::Copy, Ty::BOOL, at);
        let yes = b.const_value(Ty::I32, 9);
        let no = b.const_value(Ty::I32, u64::MAX - 6);
        let target = u32_of(b.body().label_inst.len());
        b.body_mut().label_inst.push(NONE);
        let result = b.open_scope();
        let result_body = b.open_block();
        let mut scopes = Vec::new();
        for _ in 0..depth {
            let label = u32_of(b.body().label_inst.len());
            b.body_mut().label_inst.push(NONE);
            scopes.push((label, b.open_scope(), b.open_block()));
        }
        let local = scopes.last().unwrap().0;
        let a = b.open_block();
        b.call(
            &Callee::Item {
                def: DefId::from_raw(9101),
                targs: hd_types::TyList::EMPTY,
            },
            &[],
            Providers::None,
            Ty::VOID,
            at,
        );
        b.emit(Tag::Break, local, NONE, Ty::NEVER, at);
        let a = b.close_block(a, None, Ty::NEVER, at);
        let z = b.open_block();
        b.call(
            &Callee::Item {
                def: DefId::from_raw(9102),
                targs: hd_types::TyList::EMPTY,
            },
            &[],
            Providers::None,
            Ty::VOID,
            at,
        );
        b.emit(Tag::Break, target, no.0, Ty::NEVER, at);
        let z = b.close_block(z, None, Ty::NEVER, at);
        let arms = b.refs_record(&[a, z]);
        b.emit(Tag::If, cond.0, arms, Ty::NEVER, at);
        for (label, scope, block) in scopes.into_iter().rev() {
            let block = b.close_block(block, None, Ty::VOID, at);
            b.body_mut().label_inst[label as usize] = block.0;
            b.close_scope(scope, block, Ty::VOID, at);
        }
        if effect_after {
            b.call(
                &Callee::Item {
                    def: DefId::from_raw(9104),
                    targs: hd_types::TyList::EMPTY,
                },
                &[],
                Providers::None,
                Ty::VOID,
                at,
            );
        }
        let materializer = b.open_scope();
        let literal = b.open_block();
        let literal = b.close_block(literal, Some(yes), Ty::I32, at);
        let value = b.close_scope(materializer, literal, Ty::I32, at);
        b.emit(Tag::Break, target, value.0, Ty::NEVER, at);
        let block = b.close_block(result_body, None, Ty::I32, at);
        b.body_mut().label_inst[target as usize] = block.0;
        let value = b.close_scope(result, block, Ty::I32, at);
        let root = b.close_block(root, Some(value), Ty::I32, at);
        b.finish(root, &[])
            .expect("void landing with scalar continuation")
    }

    #[test]
    fn void_landing_inherits_only_a_literal_return_and_work_is_linear() {
        let mut previous = None;
        for depth in [100, 1000] {
            let mut body = landing(depth, false);
            let n = body.len();
            super::super::WORK.with(|w| w.set(0));
            assert!(run(&mut body, hd_base::WasmTarget::Wasm32).unwrap());
            let work = super::super::WORK.with(std::cell::Cell::get);
            assert!(work < 64 * n);
            if let Some(old) = previous {
                assert!(work <= 11 * old, "{old} -> {work}");
            }
            previous = Some(work);
            assert!(!body.tags.contains(&Tag::Break));
            assert!(body.label_inst.is_empty());
            assert_eq!(body.tags.iter().filter(|&&t| t == Tag::Call).count(), 2);
        }
        let mut body = landing(3, true);
        let tags = body.tags.clone();
        let data = body.data.clone();
        assert!(!run(&mut body, hd_base::WasmTarget::Wasm32).unwrap());
        assert_eq!(body.tags, tags);
        assert_eq!(body.data, data);
    }
}
