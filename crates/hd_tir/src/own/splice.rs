//! The rebuild of a body after a pass (`docs/compiler/tir-v2.md`, "Data
//! layout of the passes"): a pass records new instructions as edits, each
//! to stand in a block before a position, operand rewrites that point a
//! use at one of them, and the statements it deletes; [`apply`] splices
//! every edit in and drops every deleted statement at once.
//!
//! A body keeps its instructions in evaluation order, with a block's
//! members and an instruction's blocks before the block or instruction
//! (the verifier's def-before-use and the passes' span reasoning read that
//! order). So an edit takes the column position just before the first
//! instruction of the statement it precedes, and after the statements
//! that run before it ([`floors`]), and the whole body is
//! renumbered once: every word that names an instruction, by the operand
//! schema, and the columns that name instructions (labels, sub-body roots,
//! fallback rows).

use hd_base::NodeIdx;
use hd_base::SliceSort as _;
use hd_types::Ty;

use super::Loc;
use crate::ir::{Body, NONE, Tag, Topology, u32_of};

/// A checked-body insertion before member `pos` of `block` (the member
/// count means its end). Operands use the old body's numbering; insertion
/// `k` may be referenced as `old_len + k` by later insertions or records.
#[derive(Clone, Copy, Debug)]
pub struct BatchInsert {
    pub block: u32,
    pub pos: u32,
    pub tag: Tag,
    pub data: [u32; 2],
    pub ty: Ty,
    pub syn: NodeIdx,
}

/// Splices a batch once, returning old-to-new instruction numbers followed
/// by inserted-to-new numbers, in batch order. `topo` describes the original
/// instruction structure. No ownership or provider construction is added.
///
/// # Errors
/// An invalid insertion position or a malformed operand during renumbering.
pub fn insert_batch(
    b: &mut Body,
    topo: &Topology,
    inserts: &[BatchInsert],
) -> Result<Vec<u32>, String> {
    edit_batch(b, topo, inserts, &[])
}

/// [`insert_batch`], which also deletes the instructions of `removed`:
/// statements and pure values that no surviving instruction uses.
///
/// # Errors
/// An invalid insertion position or a malformed operand during renumbering.
pub fn edit_batch(
    b: &mut Body,
    topo: &Topology,
    inserts: &[BatchInsert],
    removed: &[u32],
) -> Result<Vec<u32>, String> {
    if inserts.is_empty() && removed.is_empty() {
        return Ok((0..u32_of(b.len())).collect());
    }
    let mut tables = Tables::default();
    for &x in removed {
        tables.remove(x);
    }
    for edit in inserts {
        let block = edit.block as usize;
        if b.tags.get(block) != Some(&Tag::Block)
            || edit.pos as usize > b.record(b.data[block][0]).len()
        {
            return Err(format!(
                "invalid insertion position {} in block %{}",
                edit.pos, edit.block
            ));
        }
        tables.insert(edit.block, edit.pos, edit.tag, edit.data, edit.ty, edit.syn);
    }
    apply(b, topo, &mut tables)?;
    Ok(tables.new_of)
}

/// The first position at or after `pos` of `members` that is no
/// `LoanClose` or `OwnLoans`, memoized per `(block, pos)`.
fn past_closes(
    b: &Body,
    members: &[u32],
    key: (u32, u32),
    cache: &mut hd_base::HashMap<(u32, u32), u32>,
) -> u32 {
    *cache.entry(key).or_insert_with(|| {
        let mut p = key.1 as usize;
        while members
            .get(p)
            .is_some_and(|&m| matches!(b.tags[m as usize], Tag::LoanClose | Tag::OwnLoans))
        {
            p += 1;
        }
        u32_of(p)
    })
}

/// The edits of one body, and the scratch of their splicing, reused.
#[derive(Default)]
pub(crate) struct Tables {
    edits: Vec<BatchInsert>,
    /// (instruction, operand position, edit): the operand names the edit.
    rewrites: Vec<(u32, Loc, u32)>,
    /// Statements to delete, which nothing uses (a `Drop` the move pass
    /// makes unneeded).
    removed: Vec<u32>,
    dead: Vec<bool>,
    blocks: Vec<u32>,
    floor: Vec<u32>,
    anchor: Vec<(u32, u32)>,
    order: Vec<u32>,
    new_of: Vec<u32>,
    per_block: Vec<(u32, u32, u32)>,
    /// The first anchor of each source position in each inlined frame
    /// ([`frame`]), for the new instructions' anchors.
    by_syn: hd_base::HashMap<(NodeIdx, Option<u32>), u32>,
    words: Vec<u32>,
}

impl Tables {
    /// Carries sparse analysis facts through the last apply. Deleted
    /// instructions lose their facts; inserted instructions gain none.
    pub(crate) fn remap(&self, facts: &mut Vec<u32>) {
        if self.new_of.is_empty() {
            return;
        }
        facts.retain_mut(|x| {
            crate::ir::flow::charge(1);
            *x = self.new_of[*x as usize];
            *x != NONE
        });
    }

    pub(crate) fn clear(&mut self) {
        self.edits.clear();
        self.rewrites.clear();
        self.removed.clear();
    }

    /// Records a new instruction before position `pos` of block `blk`, and
    /// returns its edit number.
    pub(crate) fn insert(
        &mut self,
        blk: u32,
        pos: u32,
        tag: Tag,
        data: [u32; 2],
        ty: Ty,
        syn: NodeIdx,
    ) -> u32 {
        self.edits.push(BatchInsert {
            block: blk,
            pos,
            tag,
            data,
            ty,
            syn,
        });
        u32::try_from(self.edits.len() - 1).expect("edits")
    }

    /// Points operand `at` of instruction `inst` at edit `edit`'s value.
    pub(crate) fn rewrite(&mut self, inst: u32, at: Loc, edit: u32) {
        self.rewrites.push((inst, at, edit));
    }

    /// Deletes statement `inst`, which no instruction uses.
    pub(crate) fn remove(&mut self, inst: u32) {
        self.removed.push(inst);
    }
}

/// The body as the pending edits leave it, for a pass that walks it
/// before the splice: each deleted statement marked. The passes that read
/// it run before any pass inserts a statement.
#[derive(Default)]
pub(crate) struct Pending {
    /// Per instruction: a statement an earlier pass deleted.
    pub(crate) dead: Vec<bool>,
}

impl Pending {
    /// Reads `edits` over a body of `n` instructions.
    pub(crate) fn build(&mut self, n: usize, edits: &Tables) {
        self.dead.clear();
        self.dead.resize(n, false);
        for &x in &edits.removed {
            self.dead[x as usize] = true;
        }
    }
}

/// The inlined copy anchor `a` names, by the anchor of the call it
/// copied ([`Body::inlined_frame`]); `None` for the body's own
/// instructions, and for no anchor.
fn frame(b: &Body, a: u32) -> Option<u32> {
    b.inlined_frame(a).map(|(_, _, call)| call)
}

/// Fills `floor` with the lowest column position of an edit before each
/// instruction: past the statement that runs before it in its block, and
/// past the one before that block, and so on out. A block that another
/// instruction runs is listed too, but runs there and not where it is
/// listed, so it is no such statement.
///
/// The first instruction inside a statement is mostly later than that. It
/// is not where the statement runs a match guard, whose block the checker
/// writes with the arms, before the decision tree: the `LoanBegin` of a
/// reference that a pattern binds then stood before the reference, at the
/// guard's block.
///
/// Cost: each block's members once, from the last block, since a block
/// comes after its members.
fn floors(b: &Body, topo: &Topology, floor: &mut Vec<u32>) {
    super::fill(floor, b.len(), 0);
    for i in (0..b.len()).rev().filter(|&i| b.tags[i] == Tag::Block) {
        let mut past = floor[i];
        for &m in b.record(b.data[i][0]) {
            floor[m as usize] = past;
            if topo.owner[m as usize] == NONE {
                past = m + 1;
            }
        }
    }
}

/// Splices the edits into `b`, whose block structure is `topo`, and
/// renumbers it.
pub(crate) fn apply(b: &mut Body, topo: &Topology, t: &mut Tables) -> Result<(), String> {
    t.new_of.clear();
    if t.edits.is_empty() && t.removed.is_empty() {
        return Ok(());
    }
    let n = b.len();
    t.dead.clear();
    t.dead.resize(n, false);
    for &x in &t.removed {
        t.dead[x as usize] = true;
    }
    // A deleted loan site takes its loan along: the `LoanBegin` that names
    // it and every `LoanClose` of that begin. Begins come after their site
    // and closes name a begin, so two passes in order find them all.
    if !t.removed.is_empty() {
        for tag in [Tag::LoanBegin, Tag::LoanClose] {
            for i in 0..n {
                if b.tags[i] == tag
                    && !t.dead[i]
                    && t.dead.get(b.data[i][0] as usize) == Some(&true)
                {
                    t.dead[i] = true;
                    t.removed.push(u32_of(i));
                }
            }
        }
    }
    // A `Drop` inserted where `LoanClose`s stand goes after them: they end
    // loans on what it may release, and a close of a kept loan writes the
    // object's header; so do the `OwnLoans` uses of the counters those
    // closes change. One walk per inserted position.
    let mut closes: hd_base::HashMap<(u32, u32), u32> = hd_base::HashMap::default();
    for ed in &mut t.edits {
        if ed.tag == Tag::Drop {
            let members = b.record(b.data[ed.block as usize][0]);
            ed.pos = past_closes(b, members, (ed.block, ed.pos), &mut closes);
        }
    }
    // Each edit's column position: before the first instruction of the
    // statement it precedes, or after a block's last statement.
    if !t.edits.is_empty() {
        floors(b, topo, &mut t.floor);
    }
    t.anchor.clear();
    for (e, ed) in t.edits.iter().enumerate() {
        let members = b.record(b.data[ed.block as usize][0]);
        let at = match members.get(ed.pos as usize) {
            Some(&m) => topo.first[m as usize].max(t.floor[m as usize]),
            None => match members.last() {
                Some(&m) => m + 1,
                None => topo.first[ed.block as usize],
            },
        };
        t.anchor.push((at, u32_of(e)));
    }
    t.anchor.sort_stable();
    // Each new instruction with a source position that stands before a
    // statement takes the anchor of an instruction at its position, in
    // that statement's inlined frame, else the statement's anchor: the
    // code it emits runs for that position, so a panic it raises names its
    // line and frame (`crates/hd_wasm/DESIGN.md` §15.9). With none, its
    // calls took the anchor of the last call written before them, an
    // earlier statement's or an enclosing loop header's (#1998). One at a
    // block's end keeps none: it runs as the block exits, and its code
    // takes the scope's origin (§23.33). One pass over the body indexes
    // the anchors by position and frame, so each edit is one probe.
    let anchored = !b.anchors.is_empty() && t.edits.iter().any(|ed| ed.syn != NodeIdx::NONE);
    t.by_syn.clear();
    if anchored {
        for i in 0..n {
            let a = b.anchors[i];
            if a != NONE && b.syn[i] != NodeIdx::NONE {
                t.by_syn.entry((b.syn[i], frame(b, a))).or_insert(a);
            }
        }
    }
    // The `LoanClose`s right after a statement end its holders' loans as
    // it finishes, and the `OwnLoans` there are its counters' uses, so
    // they lend no anchor: a new instruction before them runs where the
    // statement after them does, or at the block's exit.
    // One walk per inserted position, however many edits share it.
    let mut past: hd_base::HashMap<(u32, u32), u32> = hd_base::HashMap::default();
    // Append the new instructions, numbered n.. in the old numbering.
    for ed in &t.edits {
        let members = b.record(b.data[ed.block as usize][0]);
        let at = past_closes(b, members, (ed.block, ed.pos), &mut past);
        let anchor = match members.get(at as usize) {
            Some(&m) if anchored && ed.syn != NodeIdx::NONE => {
                let next = b.anchors[m as usize];
                (t.by_syn.get(&(ed.syn, frame(b, next))).copied()).unwrap_or(next)
            }
            _ => NONE,
        };
        b.tags.push(ed.tag);
        b.data.push(ed.data);
        b.ty.push(ed.ty);
        b.syn.push(ed.syn);
        if !b.anchors.is_empty() {
            b.anchors.push(anchor);
        }
    }
    // The blocks that gain or lose members get new records.
    t.per_block.clear();
    for (e, ed) in t.edits.iter().enumerate() {
        t.per_block.push((ed.block, ed.pos, u32_of(e)));
    }
    t.per_block.sort_stable();
    t.blocks.clear();
    t.blocks.extend(t.edits.iter().map(|ed| ed.block));
    t.blocks
        .extend(t.removed.iter().map(|&x| topo.blk[x as usize]));
    t.blocks.sort_stable();
    t.blocks.dedup();
    // Every edit's block is in `blocks`, so `x` is always at the first
    // edit of `blk` or past its last.
    let mut x = 0;
    for z in 0..t.blocks.len() {
        let blk = t.blocks[z];
        let mut end = x;
        while end < t.per_block.len() && t.per_block[end].0 == blk {
            end += 1;
        }
        t.words.clear();
        let rec = b.data[blk as usize][0] as usize;
        let len = b.extra[rec] as usize;
        let mut y = x;
        for p in 0..len {
            let m = b.extra[rec + 1 + p];
            while y < end && t.per_block[y].1 as usize == p {
                t.words.push(u32_of(n) + t.per_block[y].2);
                y += 1;
            }
            if !t.dead.get(m as usize).copied().unwrap_or(false) {
                t.words.push(m);
            }
        }
        while y < end {
            t.words.push(u32_of(n) + t.per_block[y].2);
            y += 1;
        }
        let at = u32_of(b.extra.len());
        b.extra.push(u32_of(t.words.len()));
        b.extra.extend_from_slice(&t.words);
        b.data[blk as usize][0] = at;
        x = end;
    }
    for &(inst, at, e) in &t.rewrites {
        let v = u32_of(n) + e;
        match at {
            Loc::Data(w) => b.data[inst as usize][w as usize] = v,
            Loc::Extra(p) => b.extra[p as usize] = v,
        }
    }
    // The new order: each edit before its anchor, in recording order.
    t.order.clear();
    let mut a = 0;
    for i in 0..n {
        while a < t.anchor.len() && t.anchor[a].0 as usize == i {
            t.order.push(u32_of(n) + t.anchor[a].1);
            a += 1;
        }
        if !t.dead[i] {
            t.order.push(u32_of(i));
        }
    }
    while a < t.anchor.len() {
        t.order.push(u32_of(n) + t.anchor[a].1);
        a += 1;
    }
    reorder(b, &t.order, &mut t.new_of)
}

/// Keeps the instructions of `order`, in that order, and renumbers the
/// body, leaving each old instruction's new number in `new_of` (`NONE`:
/// deleted). A kept `LoanClose` of a deleted `LoanBegin` becomes an empty
/// block. A pass that rebuilds block records (moving members between
/// blocks, adding blocks) lists the result in evaluation order, a
/// block's members before the block, and every instruction it leaves out
/// is deleted with its side rows. Cost: one pass over the columns and
/// the operand words.
///
/// # Errors
/// A surviving operand that names a deleted instruction.
pub fn reorder(b: &mut Body, order: &[u32], new_of: &mut Vec<u32>) -> Result<(), String> {
    new_of.clear();
    new_of.resize(b.len(), NONE);
    for (new, &old) in order.iter().enumerate() {
        new_of[old as usize] = u32_of(new);
    }
    // A loan whose `LoanBegin` goes never began, as a decided switch's
    // dropped arm began it: its closes, which do nothing for a loan not
    // held, go with it.
    let mut empty = NONE;
    for &old in order {
        let c = old as usize;
        if b.tags[c] == Tag::LoanClose && new_of.get(b.data[c][0] as usize) == Some(&NONE) {
            if empty == NONE {
                empty = b.push_record(&[]);
            }
            b.tags[c] = Tag::Block;
            b.data[c] = [empty, NONE];
            b.ty[c] = Ty::VOID;
        }
    }
    permute_columns(b, order);
    crate::ir::renumber(b, &mut crate::ir::Through { new_of, konst: 0 })
}

/// Drops the labels whose blocks a relisting deleted (a dead arm's, a
/// cleanup suite no way out runs) and renumbers the rest, so every label
/// row names a block (invariant 5). Cost: one pass over the rows.
pub fn compact_labels(b: &mut Body) {
    let mut new_of = vec![NONE; b.label_inst.len()];
    let mut kept = Vec::with_capacity(b.label_inst.len());
    for (l, &blk) in b.label_inst.iter().enumerate() {
        if blk != NONE {
            new_of[l] = u32_of(kept.len());
            kept.push(blk);
        }
    }
    if kept.len() == b.label_inst.len() {
        return;
    }
    for i in 0..b.len() {
        let (oa, ob) = b.tags[i].operands();
        for (slot, op) in [oa, ob].into_iter().enumerate() {
            let w = b.data[i][slot];
            if op == crate::ir::Op::Label && w != NONE {
                b.data[i][slot] = new_of[w as usize];
            }
        }
    }
    b.label_inst = kept;
}

/// Puts the instruction columns in `order`: row `k` becomes old row
/// `order[k]`.
pub(crate) fn permute_columns(b: &mut Body, order: &[u32]) {
    permute(&mut b.tags, order);
    permute(&mut b.data, order);
    permute(&mut b.ty, order);
    permute(&mut b.syn, order);
    if !b.anchors.is_empty() {
        permute(&mut b.anchors, order);
    }
}

fn permute<T: Copy>(v: &mut Vec<T>, order: &[u32]) {
    let old = std::mem::take(v);
    v.extend(order.iter().map(|&o| old[o as usize]));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{BodyKind, Callee, INLINED, Providers, TirBuilder};
    use hd_base::DefId;
    use hd_types::TyList;

    /// One block of calls at source positions 10, 20 and 10, the third in
    /// an inlined copy (whose syntax node numbers are its callee's), each
    /// anchored at itself.
    fn body() -> Body {
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let root = b.open_block();
        let callee = Callee::Item {
            def: DefId::from_raw(7),
            targs: TyList::EMPTY,
        };
        for syn in [10, 20, 10] {
            b.call(
                &callee,
                &[],
                Providers::None,
                Ty::VOID,
                NodeIdx::from_raw(syn),
            );
        }
        let root = b.close_block(root, None, Ty::VOID, NodeIdx::from_raw(30));
        let mut b = b.finish(root, &[]).unwrap();
        b.anchors = (0..u32_of(b.len())).collect();
        // The third call is instruction 0 of a copy made at anchor 1.
        let third = b.tags.iter().rposition(|&t| t == Tag::Call).unwrap();
        b.anchors[third] = INLINED;
        b.inlined.frames = vec![[0, 1, 7, 1]];
        b
    }

    #[test]
    fn sparse_facts_follow_surviving_instructions_and_an_empty_apply_is_identity() {
        let mut b = body();
        let topo = Topology::new(&b);
        let root = b.sub_root[0];
        let mut edits = Tables::default();
        let mut facts = vec![0, 1, 2];
        edits.remove(1);
        edits.insert(
            root,
            0,
            Tag::Call,
            b.data[0],
            Ty::VOID,
            NodeIdx::from_raw(40),
        );
        apply(&mut b, &topo, &mut edits).unwrap();
        edits.remap(&mut facts);
        assert_eq!(facts, [1, 2]);
        assert_eq!(b.syn[facts[0] as usize], NodeIdx::from_raw(10));
        assert_eq!(b.syn[facts[1] as usize], NodeIdx::from_raw(10));
        edits.clear();
        let topo = Topology::new(&b);
        apply(&mut b, &topo, &mut edits).unwrap();
        edits.remap(&mut facts);
        assert_eq!(facts, [1, 2]);
    }

    /// The anchor of the instruction each edit `(position, syntax node)`
    /// added, in edit order.
    fn added(edits: &[(u32, u32)]) -> Vec<u32> {
        let mut b = body();
        let topo = Topology::new(&b);
        let root = b.sub_root[0];
        let mut t = Tables::default();
        for &(pos, syn) in edits {
            let syn = if syn == 0 {
                NodeIdx::NONE
            } else {
                NodeIdx::from_raw(syn)
            };
            t.insert(root, pos, Tag::FlagSet, [0, 0], Ty::VOID, syn);
        }
        let n = b.len();
        let old = b.anchors.clone();
        apply(&mut b, &topo, &mut t).unwrap();
        // The kept instructions keep their anchors; the rest are new.
        let mut kept = old.clone();
        let mut out = Vec::new();
        for &a in &b.anchors {
            if let Some(k) = kept.iter().position(|&x| x == a) {
                kept.remove(k);
            } else {
                out.push(a);
            }
        }
        assert_eq!(b.len(), n + edits.len());
        out
    }

    #[test]
    fn a_new_instruction_takes_the_anchor_of_its_source_position_in_its_frame() {
        let body = body();
        let calls: Vec<u32> = (0..body.len())
            .filter(|&i| body.tags[i] == Tag::Call)
            .map(|i| body.anchors[i])
            .collect();
        // Before the second call, at position 10: the first call's anchor,
        // not the second's (#1998).
        assert_eq!(added(&[(1, 10)]), [calls[0]]);
        // Before the third call, in the inlined copy, at position 10: the
        // copy's own instruction, not the caller's call at that number.
        assert_eq!(added(&[(2, 10)]), [calls[2]]);
        // A position no instruction of that frame has: the statement it
        // stands before.
        assert_eq!(added(&[(1, 99)]), [calls[1]]);
        // At the block's end: none, as the block's exit takes the scope's
        // origin.
        assert_eq!(added(&[(3, 20)]), [NONE]);
        // No source position: no anchor, as the emitter writes no row for
        // it.
        assert_eq!(added(&[(1, 0)]), [NONE]);
    }

    #[test]
    fn a_statement_inserted_before_a_loan_close_takes_no_anchor_of_the_close() {
        let mut tb = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let root = tb.open_block();
        let callee = Callee::Item {
            def: DefId::from_raw(7),
            targs: TyList::EMPTY,
        };
        let site = tb.call(
            &callee,
            &[],
            Providers::None,
            Ty::VOID,
            NodeIdx::from_raw(10),
        );
        let begin = tb.emit(Tag::LoanBegin, site.0, 0, Ty::VOID, NodeIdx::from_raw(10));
        tb.emit(
            Tag::LoanClose,
            begin.0,
            NONE,
            Ty::VOID,
            NodeIdx::from_raw(20),
        );
        let root = tb.close_block(root, None, Ty::VOID, NodeIdx::from_raw(30));
        let mut b = tb.finish(root, &[]).unwrap();
        b.anchors = (0..u32_of(b.len())).collect();
        let topo = Topology::new(&b);
        let mut t = Tables::default();
        // After the begin, where the close stands: before the close, but
        // with the block exit's anchor, not the close's.
        let block = b.sub_root[0];
        t.insert(
            block,
            2,
            Tag::FlagSet,
            [0, 0],
            Ty::VOID,
            NodeIdx::from_raw(20),
        );
        apply(&mut b, &topo, &mut t).unwrap();
        let tags: Vec<Tag> = b
            .record(b.data[b.sub_root[0] as usize][0])
            .iter()
            .map(|&m| b.tags[m as usize])
            .collect();
        assert_eq!(
            tags,
            [Tag::Call, Tag::LoanBegin, Tag::FlagSet, Tag::LoanClose]
        );
        let new = b.tags.iter().position(|&t| t == Tag::FlagSet).unwrap();
        assert_eq!(b.anchors[new], NONE);
    }

    /// A guarded match arm that binds a reference, as the checker writes
    /// it: the guard's block comes before the decision tree that runs it.
    #[test]
    fn an_insertion_before_a_guarded_arm_stands_after_the_arms_binding() {
        let at = NodeIdx::from_raw(1);
        let mut tb = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let callee = Callee::Item {
            def: DefId::from_raw(7),
            targs: TyList::EMPTY,
        };
        let call = |tb: &mut TirBuilder| tb.call(&callee, &[], Providers::None, Ty::VOID, at);
        let root = tb.open_block();
        let guard = tb.open_block();
        let test = call(&mut tb);
        let guard = tb.close_block(guard, Some(test), Ty::VOID, at);
        let bound = call(&mut tb);
        let leaf = tb.open_block();
        let fail = tb.open_block();
        let fail = tb.close_block(fail, None, Ty::NEVER, at);
        let arms = tb.refs_record(&[fail, fail]);
        tb.emit(Tag::Guard, guard.0, arms, Ty::NEVER, at);
        tb.close_block(leaf, None, Ty::NEVER, at);
        let root = tb.close_block(root, None, Ty::VOID, at);
        let mut b = tb.body().clone();
        b.sub_root[0] = root.0;
        let topo = Topology::new(&b);
        let n = u32_of(b.len());
        let (blk, pos) = (topo.blk[bound.0 as usize], topo.pos[bound.0 as usize]);
        assert!(
            topo.first[bound.0 as usize + 3] < bound.0,
            "the guard is within the leaf"
        );
        let begin = BatchInsert {
            block: blk,
            pos: pos + 1,
            tag: Tag::LoanBegin,
            data: [bound.0, 0],
            ty: Ty::VOID,
            syn: at,
        };
        let new_of = insert_batch(&mut b, &topo, &[begin]).unwrap();
        let (site, begin) = (new_of[bound.0 as usize], new_of[n as usize]);
        assert_eq!(b.data[begin as usize][0], site);
        assert_eq!(begin, site + 1);
    }

    /// A block that the statement itself runs is listed before it, and is
    /// no statement that runs first: a load hoisted before a loop is a
    /// value of the loop's body.
    #[test]
    fn an_insertion_before_a_loop_stands_before_the_loops_body() {
        let at = NodeIdx::from_raw(1);
        let mut tb = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let callee = Callee::Item {
            def: DefId::from_raw(7),
            targs: TyList::EMPTY,
        };
        let root = tb.open_block();
        let before = tb.call(&callee, &[], Providers::None, Ty::VOID, at);
        let label = tb.open_loop();
        let body = tb.open_block();
        let inner = tb.call(&callee, &[], Providers::None, Ty::VOID, at);
        let body = tb.close_block(body, None, Ty::VOID, at);
        let whole = tb.close_loop(label, body, Ty::VOID, at);
        let root = tb.close_block(root, None, Ty::VOID, at);
        let mut b = tb.finish(root, &[]).unwrap();
        let topo = Topology::new(&b);
        let n = b.len();
        let hoisted = BatchInsert {
            block: topo.blk[whole.0 as usize],
            pos: topo.pos[whole.0 as usize],
            tag: Tag::Call,
            data: b.data[before.0 as usize],
            ty: Ty::VOID,
            syn: at,
        };
        let new_of = insert_batch(&mut b, &topo, &[hoisted]).unwrap();
        assert_eq!(new_of[n], new_of[before.0 as usize] + 1);
        assert!(new_of[n] < new_of[inner.0 as usize]);
    }
}
