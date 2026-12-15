//! An owned body made ready to copy (#3148): ownership placed its counts
//! and drops per function, so the inliner copies them as they are and
//! derives nothing. What an elaborated body leaves to its own function's
//! boundary becomes statements where the copy stands, decided as emission
//! decides it for a call ([`crate::own::boundary::plan`]):
//!
//! - each parameter's entry: lent, arriving with its count, or owned by
//!   the body though it arrives lent, which takes a counted copy of its
//!   argument into a local of its own at the copy's start;
//! - whether the instance owns a parameter (`IntrinsicOp::ParamOwned`), a
//!   link-time value in a function, is known in a copy: the members of
//!   the arm of its `If` that runs stand in the `If`'s place;
//! - the parameter markers (`Retain` at `Entry` or `Cold`, `Release` at
//!   `Exit`), which emission reads at a function's boundary, go;
//! - the exit chains ([`Body::exit_tree`]) become labelled blocks, one
//!   per node, as emission nests them: shared, never copied per way out;
//! - the exit set of the root ([`Body::exit_drops`]) and its tail calls
//!   go: its releases are statements, and no call of a copy is a tail.
//!
//! A body is refused when a copy cannot state its boundary this way: one
//! not elaborated, one with a cancel block (it suspends), one that makes
//! a closure, a return of a borrowed value, a boundary count of the root
//! other than a parameter's marker (a capture's, a frame's, a cache's), a
//! parameter whose count a closure input transfers, and a `ParamOwned`
//! value read other than as a statement's condition.
//! Cost: O(instructions + operands), one renumbering.

use crate::Tag;
use crate::ir::count::{At, Info, Part};
use crate::ir::{Body, NONE, Phase, ReadMode, Topology, place, u32_of};
use crate::own::boundary::{self, Entry};
use crate::own::{OwnCx, operands};
use hd_types::Ty;

/// Why [`prepare`] refused a body.
pub type Refused = &'static str;

/// Makes elaborated owned body `k` of an instance whose lend mask is
/// `lends` ready to copy (module doc).
///
/// # Errors
/// What makes `k` uncopyable; `k` may then be partly rewritten, and the
/// caller drops it (it is the caller's copy).
pub fn prepare(k: &mut Body, cx: &dyn OwnCx, lends: u64) -> Result<(), Refused> {
    if k.phase != Phase::Elaborated {
        return Err("a body not elaborated");
    }
    if !k.cancel.is_empty() {
        return Err("a body with cancel blocks");
    }
    if k.tags.contains(&Tag::Closure) {
        return Err("a body that makes a closure");
    }
    if (0..k.len()).any(|i| k.tags[i] == Tag::Return && !matches!(k.data[i][1], 0 | NONE)) {
        return Err("a return of a borrowed or cancelled body");
    }
    let topo = Topology::new(k);
    let params = crate::own::params(k);
    let is_param = |l: u32| params.contains(&l);
    // What goes from the lists: the markers, then the folded values.
    let mut gone = hd_base::HashSet::default();
    let mut entry_reasons = Vec::new();
    for i in 0..k.len() {
        let Some(c) = Info::read(k, i) else {
            continue;
        };
        if matches!(c.at, At::Value | At::Operation) || topo.sub[i] != 0 {
            continue;
        }
        let marker = matches!(c.part, Part::Local(l) if is_param(l))
            && matches!(
                (k.tags[i], c.at),
                (Tag::Retain, At::Entry | At::Cold) | (Tag::Release, At::Exit)
            );
        if !marker {
            return Err("a boundary count of the root other than a parameter's");
        }
        if let (Tag::Retain, At::Entry, Part::Local(l)) = (k.tags[i], c.at, c.part) {
            entry_reasons.push((l, c.reason));
        }
        gone.insert(u32_of(i));
    }
    let input = boundary::Input {
        sub: 0,
        by_type: true,
        suspending: false,
        lends,
        closure: None,
    };
    let plan = boundary::plan(k, &topo, cx, &[input], &mut |_| {});
    let mut retained: Vec<(u32, u32)> = Vec::new();
    let mut lent = Vec::new();
    for &(l, entry) in &plan.subs[0].entry {
        match entry {
            Entry::Lent => lent.push(u32_of(l)),
            // The stated `Retain` at `Entry` the plan read, with its word.
            Entry::Retain(_) => {
                let l = u32_of(l);
                let reason = entry_reasons.iter().find(|r| r.0 == l).map_or(0, |r| r.1);
                retained.push((l, reason));
            }
            Entry::Transfer(_) => return Err("a parameter whose count a closure input transfers"),
        }
    }
    // Each `ParamOwned` of a root parameter: a known `If` condition.
    let mut ops = Vec::new();
    let mut owned_values = hd_base::HashMap::default();
    for i in 0..k.len() {
        if let Some(l) = k.param_owned(u32_of(i))
            && is_param(l)
        {
            owned_values.insert(u32_of(i), !lent.contains(&l));
        }
    }
    // Per folded `If`, the arm that runs; both arms leave the lists.
    let mut taken = hd_base::HashMap::default();
    if !owned_values.is_empty() {
        for i in 0..k.len() {
            operands(k, i, &mut ops);
            for op in &ops {
                if let Some(&owned) = owned_values.get(&op.value) {
                    if k.tags[i] != Tag::If || k.data[i][0] != op.value || k.ty[i] != Ty::VOID {
                        return Err(
                            "a parameter's ownership read other than as a statement's condition",
                        );
                    }
                    let arms = k.record(k.data[i][1]).to_vec();
                    let arm = arms.get(usize::from(!owned)).copied().unwrap_or(NONE);
                    taken.insert(u32_of(i), arm);
                    gone.extend(arms.iter().copied().filter(|&a| a != NONE));
                }
            }
        }
        gone.extend(owned_values.keys().copied());
    }
    // Every list once, members before their blocks: a folded `If` takes
    // the members of the arm that runs, already rewritten.
    for i in 0..k.len() {
        if k.tags[i] != Tag::Block {
            continue;
        }
        let old = k.record(k.data[i][0]);
        if !old
            .iter()
            .any(|m| gone.contains(m) || taken.contains_key(m))
        {
            continue;
        }
        let mut list = Vec::with_capacity(old.len());
        for &m in old {
            match taken.get(&m) {
                Some(&NONE) => {}
                Some(&arm) => list.extend_from_slice(k.record(k.data[arm as usize][0])),
                None if gone.contains(&m) => {}
                None => list.push(m),
            }
        }
        k.data[i][0] = k.push_record(&list);
    }
    k.exit_drops.retain(|&(sub, _)| sub.idx() != 0);
    k.tail_calls.clear();
    // A parameter the body keeps though it arrives lent: the copy binds
    // its argument, a borrow, to the parameter, and the body's own uses
    // move to a local of their own, which a counted copy of the argument
    // fills at the start: `Read copy`, `Retain` of it, `Store`, as
    // ownership keeps a lent value (`Retain` stored). A binding local
    // only lends (`verify_owned`, binding locals).
    let root = k.sub_root[0] as usize;
    let mut start = Vec::new();
    for (l, reason) in retained {
        let own = rename_local(k, l);
        let ty = k.local_ty[l as usize];
        let read = push(
            k,
            Tag::Read,
            [place::BARE_LOCAL | l, ReadMode::Copy as u32],
            ty,
            root,
        );
        let record = Info::new(At::Value, Part::Result, reason).write(k);
        let retain = push(k, Tag::Retain, [read, record], Ty::VOID, root);
        let store = push(
            k,
            Tag::Store,
            [place::BARE_LOCAL | own, read],
            Ty::VOID,
            root,
        );
        start.extend([read, retain, store]);
    }
    if !start.is_empty() {
        start.extend_from_slice(k.record(k.data[root][0]));
        k.data[root][0] = k.push_record(&start);
    }
    structure_exits(k)?;
    // One renumbering: what the lists still hold, members before their
    // blocks; what they no longer hold goes.
    let order = evaluation_order(k);
    let mut new_of = Vec::new();
    crate::own::splice::reorder(k, &order, &mut new_of).map_err(|_| "a refused renumbering")?;
    crate::own::splice::compact_labels(k);
    Ok(())
}

/// Appends one instruction to `k`, anchored and placed as `like`.
fn push(k: &mut Body, tag: Tag, data: [u32; 2], ty: Ty, like: usize) -> u32 {
    let at = u32_of(k.len());
    k.tags.push(tag);
    k.data.push(data);
    k.ty.push(ty);
    k.syn.push(k.syn[like]);
    if !k.anchors.is_empty() {
        k.anchors.push(k.anchors[like]);
    }
    at
}

/// States the root's exit chains ([`Body::exit_tree`]) as blocks, as
/// emission lowers them (`close_exit_tree`): one labelled block per node
/// that writes code, the oldest outermost, each run by a `Scope` whose
/// value is the value returned. A way in breaks out of its node's block
/// with that value, the node's code runs after the block, then falls
/// into the next node's code or breaks to it; the last returns. The
/// root's own end returns past every node. A node that writes nothing
/// is passed over, as emission passes it, and a way in that reaches no
/// node that writes returns plainly. The nodes stay shared: one copy of
/// each, O(the nodes and ways in), never a copy per way out.
fn structure_exits(k: &mut Body) -> Result<(), Refused> {
    let tree = std::mem::take(&mut k.exit_tree);
    let exits = std::mem::take(&mut k.exits);
    if tree.iter().any(|n| n[0] != 0) {
        return Err("an exit chain of a closure");
    }
    let mut code = Vec::with_capacity(tree.len());
    for n in &tree {
        let blk = n[1] as usize;
        if k.tags[blk] != Tag::Block || k.data[blk][1] != NONE {
            return Err("an exit node other than a block of statements");
        }
        code.push(k.data[blk][0]);
    }
    // The first node on each one's way that writes code: `next` is
    // earlier, so already known.
    let mut first = vec![NONE; tree.len()];
    let mut slot = vec![NONE; tree.len()];
    let mut kept = Vec::new();
    for j in 0..tree.len() {
        if !k.record(code[j]).is_empty() {
            slot[j] = u32_of(kept.len());
            kept.push(j);
            first[j] = u32_of(j);
        } else if let Some(&f) = first.get(tree[j][2] as usize) {
            first[j] = f;
        }
    }
    if kept.is_empty() {
        return Ok(());
    }
    let target = |j: u32| first.get(j as usize).copied().unwrap_or(NONE);
    let root = k.sub_root[0] as usize;
    let ty = k.ty[root];
    let value = |v: u32| if ty == Ty::VOID { NONE } else { v };
    let base = u32_of(k.label_inst.len());
    let empty = k.push_record(&[]);
    // The root becomes the youngest node's block: its end returns.
    let [members, tail] = k.data[root];
    let mut list = k.record(members).to_vec();
    if ty != Ty::NEVER
        && list
            .last()
            .is_none_or(|&m| k.tags[m as usize] != Tag::Return)
    {
        list.push(push(k, Tag::Return, [tail, NONE], Ty::NEVER, root));
    }
    k.data[root] = [k.push_record(&list), NONE];
    k.label_inst.resize(k.label_inst.len() + kept.len(), NONE);
    // Each way in breaks out of its node's block.
    for &(ret, node) in &exits {
        let to = target(node);
        if to != NONE {
            let at = ret as usize;
            k.tags[at] = Tag::Break;
            k.data[at] = [base + slot[to as usize], value(k.data[at][0])];
        }
    }
    // From the youngest node out: its block, the `Scope` that runs it,
    // then its code and where that goes, in the next block out.
    let mut block = u32_of(root);
    for p in (0..kept.len()).rev() {
        let j = kept[p];
        k.label_inst[(base + u32_of(p)) as usize] = block;
        let scope = push(k, Tag::Scope, [block, empty], ty, root);
        let mut list = vec![block, scope];
        list.extend_from_slice(k.record(code[j]));
        let next = target(tree[j][2]);
        let falls = if p == 0 {
            next == NONE
        } else {
            next == u32_of(kept[p - 1])
        };
        let mut end = value(scope);
        if !falls {
            list.push(if next == NONE {
                push(k, Tag::Return, [value(scope), NONE], Ty::NEVER, root)
            } else {
                let to = [base + slot[next as usize], value(scope)];
                push(k, Tag::Break, to, Ty::NEVER, root)
            });
            end = NONE;
        }
        let list = k.push_record(&list);
        block = push(k, Tag::Block, [list, end], ty, root);
    }
    k.sub_root[0] = block;
    Ok(())
}

/// Each instruction the sub-bodies' lists hold, a block's members before
/// it, in list order; the other sub-bodies' (a deleted closure's empty
/// root) first, so the root is last, as a copy takes it. O(instructions).
fn evaluation_order(k: &Body) -> Vec<u32> {
    let mut order = Vec::with_capacity(k.len());
    let mut stack: Vec<(u32, bool)> = Vec::new();
    let roots = k.sub_root.iter().skip(1).chain(k.sub_root.first());
    for &root in roots {
        if root == NONE {
            continue;
        }
        stack.push((root, false));
        while let Some((x, done)) = stack.pop() {
            if done || k.tags[x as usize] != Tag::Block {
                order.push(x);
                continue;
            }
            stack.push((x, true));
            let list = k.record(k.data[x as usize][0]);
            stack.extend(list.iter().rev().map(|&m| (m, false)));
        }
    }
    order
}

/// A new local of `k` that takes every use of local `from`: each place
/// rooted at it, each capture of it and its storage rows. `from` keeps
/// its parameter flag and nothing else. Returns the new local.
/// Cost: O(instructions + captures + storage rows).
fn rename_local(k: &mut Body, from: u32) -> u32 {
    let to = u32_of(k.local_ty.len());
    let f = from as usize;
    k.local_ty.push(k.local_ty[f]);
    k.local_name.push(k.local_name[f]);
    k.local_syn.push(k.local_syn[f]);
    k.local_flags
        .push(k.local_flags[f] & !crate::ir::local_flags::PARAM);
    let mut records = hd_base::HashSet::default();
    for i in 0..k.len() {
        let (oa, ob) = k.tags[i].operands();
        for (side, op) in [oa, ob].into_iter().enumerate() {
            let w = k.data[i][side];
            if op != crate::ir::Op::Place || w == crate::ir::NONE {
                continue;
            }
            if w == place::BARE_LOCAL | from {
                k.data[i][side] = place::BARE_LOCAL | to;
            } else if w & place::BARE_LOCAL == 0
                && k.extra.get(w as usize + 1) == Some(&place::ROOT_LOCAL)
                && k.extra.get(w as usize + 2) == Some(&from)
                && records.insert(w)
            {
                k.extra[w as usize + 2] = to;
            }
        }
    }
    for l in &mut k.cap_local {
        if l.raw() == from {
            *l = hd_base::LocalId::from_raw(to);
        }
    }
    for row in &mut k.storage {
        if row.1.raw() == from {
            row.1 = hd_base::LocalId::from_raw(to);
        }
    }
    hd_base::SliceSort::sort_stable_by_key(&mut k.storage[..], |r| (r.0.raw(), r.1.raw()));
    to
}

#[cfg(test)]
mod tests {
    use crate::Tag;
    use crate::ir::count::At;
    use crate::ir::{Body, BodyKind, Callee, Providers, ReadMode, TirBuilder, local_flags, u32_of};
    use crate::own::OwnScratch;
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_types::{Ty, TyList};

    fn call(b: &mut TirBuilder, def: u32, args: &[crate::ir::Ref], ty: Ty) -> crate::ir::Ref {
        let callee = Callee::Item {
            def: DefId::from_raw(def),
            targs: TyList::EMPTY,
        };
        b.call(&callee, args, Providers::None, ty, NodeIdx::from_raw(1))
    }

    /// The test context of a body that does not suspend, whose callee `4`
    /// takes its argument owned, as its instance's ABI says.
    struct Flat;

    crate::own::test_cx::own_cx!(
        Flat,
        [
            temporary_owner_name,
            counted,
            pass_value,
            may_write,
            parts,
            received,
            holds_coll
        ],
        {
            fn suspending(&self, _: DefId) -> bool {
                false
            }

            fn parameter_count(&self, _: DefId) -> Option<usize> {
                Some(1)
            }

            fn holds_drop(&self, ty: Ty) -> crate::own::Tri {
                crate::own::OwnCx::holds_drop(&crate::own::tests::Cx, ty)
            }

            fn pass(&self, callee: &Callee, _: usize, _: usize) -> crate::own::Pass {
                match callee {
                    Callee::Item { def, .. } if [4, 9].contains(&def.raw()) => {
                        crate::own::Pass::Owned
                    }
                    _ => crate::own::Pass::Lent,
                }
            }
        }
    );

    /// [`Flat`], whose instances' ABI lends each parameter, which the
    /// passes read as owned: a body that keeps one takes its count at
    /// entry.
    struct LentIn;

    crate::own::test_cx::own_cx!(
        LentIn,
        [
            temporary_owner_name,
            counted,
            pass,
            pass_value,
            may_write,
            parts,
            received,
            holds_coll
        ],
        {
            fn suspending(&self, _: DefId) -> bool {
                false
            }

            fn parameter_count(&self, _: DefId) -> Option<usize> {
                Some(1)
            }

            fn holds_drop(&self, ty: Ty) -> crate::own::Tri {
                crate::own::OwnCx::holds_drop(&crate::own::tests::Cx, ty)
            }

            fn parameter_mode(&self, _: Ty, _: bool) -> crate::own::ParameterMode {
                crate::own::ParameterMode::Lent
            }
        }
    );

    /// A callee of one string parameter `s` that one way out sends to an
    /// owned call and the other only lends: the body owns it from its
    /// entry, and releases it at the other.
    fn consumer(cx: &dyn crate::own::OwnCx) -> Body {
        let n = NodeIdx::from_raw(1);
        let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
        let blk = b.open_block();
        let s = b.local(Ty::STRING, Symbol::from_raw(0), local_flags::PARAM, n);
        let c = call(&mut b, 6, &[], Ty::BOOL);
        let then = b.open_block();
        let r = b.get(s, ReadMode::Copy, Ty::STRING, n);
        call(&mut b, 9, &[r], Ty::VOID);
        let one = call(&mut b, 5, &[], Ty::I32);
        b.emit(Tag::Return, one.0, crate::ir::NONE, Ty::NEVER, n);
        let then = b.close_block(then, None, Ty::VOID, n);
        let arms = b.refs_record(&[then]);
        b.emit(Tag::If, c.0, arms, Ty::VOID, n);
        let r = b.get(s, ReadMode::Copy, Ty::STRING, n);
        call(&mut b, 8, &[r], Ty::VOID);
        let two = call(&mut b, 5, &[], Ty::I32);
        let root = b.close_block(blk, Some(two), Ty::I32, n);
        owned(b.finish(root, &[]).expect("verifies"), cx)
    }

    /// A callee of one string parameter, read in each arm, that makes a
    /// string of its own and leaves three ways: two returns, which share
    /// the nodes that release them, and its end, which releases them in
    /// place.
    fn releaser(cx: &dyn crate::own::OwnCx) -> Body {
        let n = NodeIdx::from_raw(1);
        let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
        let blk = b.open_block();
        let s = b.local(Ty::STRING, Symbol::from_raw(0), local_flags::PARAM, n);
        let t = b.local(Ty::STRING, Symbol::from_raw(2), 0, n);
        let made = call(&mut b, 7, &[], Ty::STRING);
        b.set(t, made, n);
        for c in [6, 10] {
            let c = call(&mut b, c, &[], Ty::BOOL);
            let then = b.open_block();
            let r = b.get(s, ReadMode::Copy, Ty::STRING, n);
            call(&mut b, 8, &[r], Ty::VOID);
            let one = call(&mut b, 5, &[], Ty::I32);
            b.emit(Tag::Return, one.0, crate::ir::NONE, Ty::NEVER, n);
            let then = b.close_block(then, None, Ty::VOID, n);
            let arms = b.refs_record(&[then]);
            b.emit(Tag::If, c.0, arms, Ty::VOID, n);
        }
        let r = b.get(t, ReadMode::Copy, Ty::STRING, n);
        call(&mut b, 8, &[r], Ty::VOID);
        let two = call(&mut b, 5, &[], Ty::I32);
        let root = b.close_block(blk, Some(two), Ty::I32, n);
        owned(b.finish(root, &[]).expect("verifies"), cx)
    }

    /// The `Drop`s of `b`: each place's, in order.
    fn drops(b: &Body) -> usize {
        tags(b, Tag::Drop)
    }

    #[test]
    fn exit_chains_become_blocks_each_node_once() {
        for (cx, lends) in [(&Flat as &dyn crate::own::OwnCx, 0), (&LentIn, 1)] {
            let k = releaser(cx);
            assert!(!k.exit_tree.is_empty(), "{}", crate::own::tests::show(&k));
            let (nodes, ways) = (k.exit_tree.len(), k.exits.len());
            assert!(ways >= 2);
            let around = drops(&caller(cx).0);
            let before = drops(&k);
            let b = copied(k, cx, lends);
            assert!(b.exit_tree.is_empty() && b.exits.is_empty());
            // Every node's code once: no more `Drop`s than the callee
            // held, whatever the number of ways in.
            assert!(
                drops(&b) <= around + before,
                "{}",
                crate::own::tests::show(&b)
            );
            let scopes = tags(&b, Tag::Scope) - tags(&caller(cx).0, Tag::Scope);
            assert!(
                scopes <= 1 + nodes,
                "{nodes} nodes, {ways} ways in\n{}",
                crate::own::tests::show(&b)
            );
        }
    }

    #[test]
    fn a_copy_keeps_its_locals_storage_and_forwarding_rows() {
        let mut k = consumer(&LentIn);
        super::prepare(&mut k, &LentIn, 1).expect("prepares");
        let read = (0..k.len())
            .find(|&i| k.tags[i] == Tag::Read)
            .expect("a read");
        let user = (read + 1..k.len())
            .find(|&i| k.tags[i] == Tag::Call)
            .expect("a call");
        let local = k.view(k.data[read][0]).local().expect("a local");
        k.storage.push((
            hd_base::SubId::from_raw(0),
            hd_base::LocalId::from_raw(local),
            crate::ir::Storage::Cell,
        ));
        k.forwarded_reads.push((u32_of(user), u32_of(read)));
        let (mut b, at) = caller(&LentIn);
        let locals = u32_of(b.local_ty.len());
        let site = super::super::Site {
            call: at,
            copy: k,
            by_value: 0,
            by_ref: 0,
            places: 0,
            callee: false,
        };
        assert_eq!(
            super::super::inline_calls(&mut b, vec![site]),
            Ok(vec![true])
        );
        let row = b.storage[0];
        assert_eq!((row.0.raw(), row.1.raw()), (0, locals + local));
        let (user, read) = b.forwarded_reads[0];
        assert_eq!(b.tags[user as usize], Tag::Call);
        assert_eq!(
            b.view(b.data[read as usize][0]).local(),
            Some(locals + local)
        );
    }

    /// A caller that makes a string, passes it to the callee `4`, and
    /// reads it again after.
    fn caller(cx: &dyn crate::own::OwnCx) -> (Body, usize) {
        let n = NodeIdx::from_raw(1);
        let mut b = TirBuilder::new(DefId::from_raw(3), BodyKind::Fn);
        let blk = b.open_block();
        let t = b.local(Ty::STRING, Symbol::from_raw(1), 0, n);
        let made = call(&mut b, 7, &[], Ty::STRING);
        b.set(t, made, n);
        let r = b.get(t, ReadMode::Copy, Ty::STRING, n);
        let site = call(&mut b, 4, &[r], Ty::I32);
        let r = b.get(t, ReadMode::Copy, Ty::STRING, n);
        call(&mut b, 8, &[r], Ty::VOID);
        let root = b.close_block(blk, Some(site), Ty::I32, n);
        let body = owned(b.finish(root, &[]).expect("verifies"), cx);
        let at = (0..body.len())
            .find(|&i| {
                body.tags[i] == Tag::Call
                    && matches!(super::super::plain_call(&body, i),
                        Some(Callee::Item { def, .. }) if def == DefId::from_raw(4))
            })
            .expect("the call");
        (body, at)
    }

    fn owned(mut body: Body, cx: &dyn crate::own::OwnCx) -> Body {
        crate::own::test_cx::run(&mut body, cx, &mut OwnScratch::default()).expect("passes");
        crate::own::elaborate(&mut body, cx).expect("elaborates");
        body
    }

    #[test]
    fn whether_the_instance_owns_a_parameter_is_a_constant_in_a_copy() {
        for (cx, lends, drops) in [(&LentIn as &dyn crate::own::OwnCx, 1, 0), (&Flat, 0, 1)] {
            let k = lender(cx);
            assert!(
                (0..k.len()).any(|i| k.param_owned(u32_of(i)).is_some()),
                "{}",
                crate::own::tests::show(&k)
            );
            let b = copied(k, cx, lends);
            assert!((0..b.len()).all(|i| b.param_owned(u32_of(i)).is_none()));
            assert_eq!(boundary_counts(&b), 0);
            // The copy's release of its parameter: none where it was lent,
            // one where it arrived with its count.
            let copy = (0..b.len())
                .find(|&i| b.tags[i] == Tag::Scope)
                .expect("the copy");
            let inside = (0..copy)
                .filter(|&i| b.tags[i] == Tag::Drop && b.view(b.data[i][0]).local() == Some(1))
                .count();
            assert_eq!(inside, drops, "{}", crate::own::tests::show(&b));
        }
    }

    /// A callee of one string parameter that it only lends.
    fn lender(cx: &dyn crate::own::OwnCx) -> Body {
        let n = NodeIdx::from_raw(1);
        let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
        let blk = b.open_block();
        let s = b.local(Ty::STRING, Symbol::from_raw(0), local_flags::PARAM, n);
        for _ in 0..2 {
            let r = b.get(s, ReadMode::Copy, Ty::STRING, n);
            call(&mut b, 8, &[r], Ty::VOID);
        }
        let two = call(&mut b, 5, &[], Ty::I32);
        let root = b.close_block(blk, Some(two), Ty::I32, n);
        owned(b.finish(root, &[]).expect("verifies"), cx)
    }

    /// `callee` prepared as an instance of lend mask `lends`, copied into
    /// [`caller`]: the caller, which the owned verifier accepts.
    fn copied(callee: Body, cx: &dyn crate::own::OwnCx, lends: u64) -> Body {
        let mut k = callee;
        super::prepare(&mut k, cx, lends).expect("prepares");
        let (mut b, at) = caller(cx);
        let site = super::super::Site {
            call: at,
            copy: k,
            by_value: 0,
            by_ref: 0,
            places: 0,
            callee: false,
        };
        let done = super::super::inline_calls(&mut b, vec![site]).expect("copies");
        assert_eq!(done, [true]);
        let errs = crate::ir::verify_owned(&b, cx);
        assert!(
            errs.is_empty(),
            "{errs:?}\n{}\nborrowed {:?} exit {:?}",
            crate::own::tests::show(&b),
            b.inlined.borrowed,
            b.exit_drops
        );
        b
    }

    /// Whether `b` holds a count statement its function's boundary
    /// lowers: one a copy may not keep.
    fn boundary_counts(b: &Body) -> usize {
        (0..b.len())
            .filter(|&i| {
                crate::ir::count::Info::read(b, i)
                    .is_some_and(|c| !matches!(c.at, At::Value | At::Operation))
            })
            .count()
    }

    fn tags(b: &Body, tag: Tag) -> usize {
        b.tags.iter().filter(|&&t| t == tag).count()
    }

    #[test]
    fn a_parameter_the_body_keeps_takes_its_count_where_the_copy_starts() {
        let k = consumer(&LentIn);
        assert!(boundary_counts(&k) > 0, "its entry marker");
        let stated = (0..k.len())
            .filter(|&i| {
                k.tags[i] == Tag::Retain
                    && crate::ir::count::Info::read(&k, i)
                        .is_some_and(|c| matches!(c.at, At::Value | At::Operation))
            })
            .count();
        let around = tags(&caller(&LentIn).0, Tag::Retain);
        let b = copied(k, &LentIn, 1);
        assert_eq!(boundary_counts(&b), 0, "{}", crate::own::tests::show(&b));
        // The entry's count is one `Retain` of a copy read of the
        // argument, stored into the body's own local.
        let retains: Vec<usize> = (0..b.len()).filter(|&i| b.tags[i] == Tag::Retain).collect();
        assert_eq!(
            retains.len(),
            around + stated + 1,
            "{}",
            crate::own::tests::show(&b)
        );
        let read = b.data[retains[0]][0] as usize;
        assert_eq!(b.tags[read], Tag::Read);
        assert_eq!(b.data[read][1], ReadMode::Copy as u32);
    }

    #[test]
    fn a_lent_parameter_is_owned_by_no_copy() {
        let b = copied(lender(&LentIn), &LentIn, 1);
        assert!((0..b.len()).all(|i| b.param_owned(u32_of(i)).is_none()));
        assert_eq!(tags(&b, Tag::Retain), 0, "{}", crate::own::tests::show(&b));
        assert_eq!(boundary_counts(&b), 0);
    }

    #[test]
    fn a_parameter_that_arrives_with_its_count_needs_none_at_the_start() {
        let k = consumer(&Flat);
        let around = tags(&caller(&Flat).0, Tag::Retain);
        let b = copied(k, &Flat, 0);
        assert_eq!(
            tags(&b, Tag::Retain),
            around,
            "{}",
            crate::own::tests::show(&b)
        );
        assert_eq!(boundary_counts(&b), 0);
    }

    #[test]
    fn a_suspending_body_is_refused() {
        let mut k = consumer(&crate::own::tests::Cx);
        assert!(super::prepare(&mut k, &crate::own::tests::Cx, 0).is_err());
    }
}
