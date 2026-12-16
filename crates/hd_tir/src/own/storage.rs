//! Where each local lives (`docs/compiler/ownership.md#ownership-per-instance`,
//! "Ownership Per Instance"): per sub-body, a frame slot or a cell for a local whose
//! address a thin reference takes or a closure shares, and Wasm locals
//! for every other (no row). Migration step 17 is in
//! git history at 7ccbb4ea8, `docs/future-work/OWNERSHIP_ARCHITECTURE.md`.
//! Written right after `frame::run`, whose
//! `ref_word::FRAME` marks the slot rule reads. In a root that runs over
//! a suspension frame, a slot is a slot of that frame (#1707, #3144,
//! [`framed_slots`]).
//!
//! Collection's choices then reach each instance body's rows before
//! emission ([`settle`], `docs/future-work/INSTANCE_TIR.md` at 421bcec83 step 7a): a
//! promoted argument reads its local's value, and a frame slot whose
//! `Await` calls no known body is a cell, as that await counts its
//! arguments. A build with no runtime has no slots; the emitter reads it.

use super::{OwnCx, splice};
use crate::ir::{
    Body, BodyKind, CaptureMode, NONE, Nest, Op, Proj, Root, Storage, Tag, Topology, box_word,
    local_flags, ref_word, u32_of,
};
use hd_base::{LocalId, SubId};
use hd_types::Ty;

/// The local `Ref` `i` of `b` takes a reference to the storage of, or to
/// a field path of.
fn field_ref(b: &Body, i: usize) -> Option<usize> {
    let p = (b.tags[i] == Tag::Ref).then(|| b.view(b.data[i][0]))?;
    let Root::Local(l) = p.root else {
        return None;
    };
    p.steps(b)
        .all(|s| matches!(s, Proj::Field(_)))
        .then_some(l as usize)
}

/// [`field_ref`] of a thin reference, a root of a cell or a slot.
fn root_of(b: &Body, cx: &dyn OwnCx, i: usize) -> Option<usize> {
    let thin = |_: &usize| {
        !cx.reference_target(b.ty[i])
            .is_some_and(|t| cx.trait_value(t))
    };
    field_ref(b, i).filter(thin)
}

/// Immutable recursive names are reconstructed function values, including
/// when another closure captures them. Their initialization capture does
/// not imply a shared cell. Build once for an immutable body, then query in
/// constant time. Construction is linear in instructions, referenced capture
/// rows, Ref path words, retained shared rows and locals, with no input-depth
/// recursion or repeated body search.
pub struct RecursiveBindings {
    recursive: Vec<bool>,
    own: Vec<Option<LocalId>>,
}

impl RecursiveBindings {
    #[must_use]
    pub fn new(b: &Body) -> Self {
        let mut addressed = vec![false; b.local_ty.len()];
        crate::ir::flow::charge(b.local_ty.len());
        for &(_, capture) in &b.inlined.shared {
            addressed[b.cap_local[capture as usize].idx()] = true;
            crate::ir::flow::charge(1);
        }
        for i in 0..b.len() {
            crate::ir::flow::charge(1);
            if b.tags[i] != Tag::Ref {
                continue;
            }
            let Some(place) = b.decode_place(b.data[i][0]) else {
                continue;
            };
            crate::ir::flow::charge(place.proj.len());
            if let crate::ir::PlaceRoot::Local(l) = place.root
                && place.proj.iter().all(|s| matches!(s, Proj::Field(_)))
            {
                addressed[l.idx()] = true;
            }
        }
        let mut recursive = vec![false; b.local_ty.len()];
        let mut own = vec![None; b.len()];
        for (ci, slot) in own.iter_mut().enumerate() {
            crate::ir::flow::charge(1);
            if b.tags[ci] != Tag::Closure || b.syn[ci] == hd_base::NodeIdx::NONE {
                continue;
            }
            let rec = b.record(b.data[ci][1]);
            let (start, n) = (rec[0] as usize, rec[1] as usize);
            for &l in &b.cap_local[start..start + n] {
                crate::ir::flow::charge(1);
                if b.local_flags[l.idx()] & crate::ir::local_flags::SHORT != 0
                    && b.local_syn[l.idx()] == b.syn[ci]
                    && !addressed[l.idx()]
                {
                    *slot = Some(l);
                    recursive[l.idx()] = true;
                    break;
                }
            }
        }
        Self { recursive, own }
    }

    #[must_use]
    pub fn self_local(&self, ci: usize) -> Option<LocalId> {
        self.own.get(ci).copied().flatten()
    }

    #[must_use]
    pub fn capture_mode(&self, local: LocalId, mode: CaptureMode) -> CaptureMode {
        if mode.shares() && self.recursive[local.idx()] {
            CaptureMode::Copy
        } else {
            mode
        }
    }
}

/// The captures of closure `ci`: each local, and whether it is shared
/// through a cell.
pub fn captures<'a>(
    b: &'a Body,
    ci: usize,
    recursive: &'a RecursiveBindings,
) -> impl Iterator<Item = (LocalId, bool)> + 'a {
    let rec = b.record(b.data[ci][1]);
    let (start, n) = (rec[0] as usize, rec[1] as usize);
    let own = recursive.self_local(ci);
    (start..start + n)
        .map(|c| (c, b.cap_local[c]))
        .filter(move |&(_, l)| Some(l) != own)
        .map(|(c, l)| {
            let shares = b
                .cap_mode
                .get(c)
                .is_some_and(|&m| recursive.capture_mode(l, m).shares());
            (l, shares)
        })
}

/// The locals of `roots` that live in a slot of the root's frame: every
/// `Ref` of their storage is a local reference of a frame local in the
/// root, and no closure captures them; or every capture of them is a
/// frame cell's (`CaptureMode::Frame`) and every `Ref` of them is local
/// and in the root.
fn slots(b: &Body, topo: &Topology, roots: &[bool]) -> Vec<bool> {
    let n = b.local_ty.len();
    let (mut out, mut frame_cell) = (roots.to_vec(), vec![None::<bool>; n]);
    for (c, m) in b.cap_local.iter().zip(&b.cap_mode) {
        out[c.idx()] = false;
        let all = frame_cell[c.idx()].unwrap_or(true);
        frame_cell[c.idx()] = Some(all && *m == CaptureMode::Frame);
    }
    let mut cell: Vec<bool> = frame_cell.iter().map(|f| *f == Some(true)).collect();
    for i in 0..b.len() {
        if b.tags[i] != Tag::Ref {
            continue;
        }
        let Some(l) = b.local_in_place(b.data[i][0]).map(LocalId::idx) else {
            continue;
        };
        let w = b.data[i][1];
        let frame = ref_word::LOCAL | ref_word::FRAME;
        if w & frame != frame || topo.sub[i] != 0 {
            out[l] = false;
        }
        if w & ref_word::LOCAL == 0 || topo.sub[i] != 0 {
            cell[l] = false;
        }
    }
    (0..n).map(|l| out[l] || cell[l]).collect()
}

/// The locals of `roots` that live in a slot of a suspending root's
/// frame object (#1707): locals of the root, not parameters, that no
/// closure captures, and whose every `Ref` of their storage is a local
/// reference in the root with one use, through same-value coercions:
///
/// - an argument of an `Await`, which calls its callee's body directly
///   and keeps the reference uncounted in its own frame. The caller's
///   frame, which holds the slot, outlives that frame: the caller tears
///   the child down before its own locals' ends, on cancellation too.
/// - an argument of a `Call` whose result is `void` or `bool` (#3144). A
///   local reference parameter outlives nothing the call returns
///   (`ref.local`), a synchronous call never suspends its caller, and a
///   result that narrow holds no address, so nothing points into the
///   slot once the call returns. This is LLVM's coroutine frame
///   (`CoroFrame`), which keeps every non-escaping alloca in the one
///   frame allocation rather than a heap object each. A root with no
///   frame yet makes it at the slot's first store, and a Ready exit
///   frees it with no count, so any number of such locals cost one
///   allocation per run where each cell cost one.
///
/// One scan of the body after a scan of its locals, and none when no
/// local is a candidate.
fn framed_slots(b: &Body, topo: &Topology, roots: &[bool]) -> Vec<bool> {
    use crate::ir::local_flags;
    // Each `Ref` of a candidate's storage, or a same-value coercion of
    // one: unseen, then passed once (to an await, a narrow call or a
    // coercion that is passed in turn), or used otherwise (any other use
    // or a second one).
    const UNTRACKED: u8 = 0;
    const UNSEEN: u8 = 1;
    const PASSED: u8 = 2;
    const OTHER: u8 = 3;
    let mut out: Vec<bool> = (0..b.local_ty.len())
        .map(|l| roots[l] && b.local_flags[l] & local_flags::PARAM == 0)
        .collect();
    for c in &b.cap_local {
        out[c.idx()] = false;
    }
    if !out.iter().any(|&o| o) {
        return out;
    }
    let mut state = vec![UNTRACKED; b.len()];
    for (i, st) in state.iter_mut().enumerate() {
        if b.tags[i] != Tag::Ref {
            continue;
        }
        let Some(l) = b.local_in_place(b.data[i][0]).map(LocalId::idx) else {
            continue;
        };
        if b.data[i][1] & ref_word::LOCAL == 0 || topo.sub[i] != 0 {
            out[l] = false;
        } else if out[l] {
            *st = UNSEEN;
        }
    }
    // Insertion calls this before emitting ownership statements (invariant 22).
    let mut ops = Vec::new();
    // The `Ref` each tracked value starts from: a coercion's is its
    // operand's. Operands precede their users, so one forward scan.
    let mut origin: Vec<usize> = (0..b.len()).collect();
    for j in 0..b.len() {
        super::operands(b, j, &mut ops);
        for op in &ops {
            let v = op.value as usize;
            if state[v] == UNTRACKED {
                continue;
            }
            let arg = topo.sub[j] == 0 && matches!(op.role, crate::ir::Role::Arg(_));
            let passes = match b.tags[j] {
                Tag::Await => arg,
                Tag::Call => arg && (b.ty[j] == Ty::VOID || b.ty[j] == Ty::BOOL),
                _ => b.same_value_coercion(j),
            };
            state[v] = if passes && state[v] == UNSEEN {
                PASSED
            } else {
                OTHER
            };
            if b.tags[j] == Tag::Coerce && state[v] == PASSED {
                state[j] = UNSEEN;
                origin[j] = origin[v];
            }
        }
    }
    for (i, &st) in state.iter().enumerate() {
        if !matches!(st, UNSEEN | OTHER) {
            continue;
        }
        if let Some(l) = b.local_in_place(b.data[origin[i]][0]).map(LocalId::idx) {
            out[l] = false;
        }
    }
    out
}

/// How many roots of `b` take each local, and whether a closure shares
/// it. One walk of the body and of its captures.
/// Per local, the references that take its storage and whether a closure
/// shares it. A reference in a closure's body to a capture it copies takes
/// the body's copy, in its environment, so it roots no storage of the
/// local's own (`subs`: each instruction's sub-body).
fn census(
    b: &Body,
    cx: &dyn OwnCx,
    recursive: &RecursiveBindings,
    subs: &[u32],
    mut instruction: impl FnMut(usize),
) -> (Vec<u32>, Vec<bool>) {
    let (mut refs, mut shared) = (vec![0; b.local_ty.len()], vec![false; b.local_ty.len()]);
    let mut copies = hd_base::HashSet::<(u32, usize)>::default();
    for i in (0..b.len()).filter(|&i| b.tags[i] == Tag::Closure) {
        for (l, s) in captures(b, i, recursive) {
            shared[l.idx()] |= s;
            if !s {
                copies.insert((b.data[i][0], l.idx()));
            }
        }
    }
    for (i, &sub) in subs.iter().enumerate() {
        instruction(i);
        if let Some(l) = root_of(b, cx, i)
            && !copies.contains(&(sub, l))
        {
            refs[l] += 1;
        }
    }
    for &(_, capture) in &b.inlined.shared {
        shared[b.cap_local[capture as usize].idx()] = true;
    }
    (refs, shared)
}

/// The kind of each local's cell in sub-body 0: static data for every
/// one of a handle body, which runs once per instance
/// (`annot.handle.constants`), and in a top-level initializer for each
/// local an `&e` takes (`ref.expr.allocate`), which the binding may keep
/// for the whole program; else a heap cell. One walk of an initializer.
fn cell_kinds(b: &Body) -> Vec<Storage> {
    let all = if b.kind == BodyKind::Handle {
        Storage::Static
    } else {
        Storage::Cell
    };
    let mut out = vec![all; b.local_ty.len()];
    if b.kind == BodyKind::Init {
        for i in 0..b.len() {
            crate::ir::flow::charge(1);
            if b.tags[i] == Tag::Ref
                && b.data[i][1] & ref_word::LOCAL != 0
                && let Some(l) = b.local_in_place(b.data[i][0])
            {
                out[l.idx()] = Storage::Static;
            }
        }
    }
    out
}

/// Writes `b.storage` in linear time in instructions, locals, sub-bodies,
/// place accesses, captures and storage rows, plus reference-path walks.
///
/// Like rustc's per-MIR-body locals, only locals present in a sub-body have
/// rows there. hd's shared local IDs require an explicit incidence index.
pub(crate) fn run(b: &mut Body, topo: &Topology, cx: &dyn OwnCx, framed: bool) {
    let n = b.local_ty.len();
    let recursive = RecursiveBindings::new(b);
    let mut uses = vec![Vec::new(); n];
    let mut copies = hd_base::HashSet::default();
    // Where a shared local needs its cell: in a sub-body whose own
    // closures share it, one that receives it shared, and one that takes
    // a reference of it. A sub-body that holds it by value (a crossing
    // closure's capture) needs a cell of its own only when its closures
    // share it, as a parameter a closure shares does; one that only passes
    // it on by value to a crossing needs none.
    let mut made_shared = hd_base::HashSet::default();
    let mut needs_cell = hd_base::HashSet::default();
    crate::ir::flow::charge(n + b.sub_root.len());
    let (refs, shared) = census(b, cx, &recursive, &topo.sub, |i| {
        crate::ir::flow::charge(1);
        let sub = topo.sub[i];
        if let Some(l) = root_of(b, cx, i) {
            needs_cell.insert((sub, l));
        }
        let (a, w) = b.tags[i].operands();
        for (kind, word) in [(a, b.data[i][0]), (w, b.data[i][1])] {
            if kind == Op::Place
                && let Root::Local(l) = b.view(word).root
            {
                crate::ir::flow::charge(1);
                uses[l as usize].push(sub);
            }
        }
        if b.tags[i] == Tag::Closure {
            let child = b.data[i][0];
            for (l, shared) in captures(b, i, &recursive) {
                crate::ir::flow::charge(1);
                uses[l.idx()].extend([sub, child]);
                if shared {
                    made_shared.insert((sub, l.idx()));
                    needs_cell.extend([(sub, l.idx()), (child, l.idx())]);
                } else {
                    copies.insert((child, l.idx()));
                }
            }
        }
    });
    for &(sub, capture) in &b.inlined.shared {
        crate::ir::flow::charge(1);
        let l = b.cap_local[capture as usize].idx();
        uses[l].push(sub.raw());
        needs_cell.insert((sub.raw(), l));
    }
    let roots: Vec<bool> = refs.iter().map(|&r| r > 0).collect();
    let mut rows = vec![Vec::new(); b.sub_root.len()];
    if roots
        .iter()
        .zip(&shared)
        .any(|(&root, &shared)| root || shared)
    {
        let slot = if framed {
            framed_slots(b, topo, &roots)
        } else {
            slots(b, topo, &roots)
        };
        // A view's slot is in the frame of the one sub-body that takes its
        // address (#3136); every other slot is the root's.
        let views = super::frame::view_homes(b, topo);
        let kinds = cell_kinds(b);
        let mut seen = vec![NONE; b.sub_root.len()];
        // Visiting locals in order makes each sub-body's rows sorted without
        // sorting or scanning all locals again for every closure.
        for (l, subs) in uses.into_iter().enumerate() {
            crate::ir::flow::charge(1);
            if !roots[l] && !shared[l] {
                continue;
            }
            for sub in subs {
                crate::ir::flow::charge(1);
                let s = sub as usize;
                if s >= rows.len()
                    || seen[s] == u32_of(l)
                    || (copies.contains(&(sub, l)) && !made_shared.contains(&(sub, l)))
                    || (shared[l] && !needs_cell.contains(&(sub, l)))
                {
                    continue;
                }
                seen[s] = u32_of(l);
                let storage = match (s, slot[l]) {
                    _ if views[l] == sub => Storage::Slot,
                    (0, true) => Storage::Slot,
                    (0, false) => kinds[l],
                    _ => Storage::Cell,
                };
                rows[s].push((SubId::from_raw(sub), LocalId::from_raw(u32_of(l)), storage));
            }
        }
    }
    b.storage = rows.into_iter().flatten().collect();
}

/// Each local's declaration, by instruction: its first whole store
/// outside a closure that captures it, where it is initialized
/// (`overwrites.rs`), or `NONE` (a parameter's value arrives with the
/// call). `subs` is each instruction's sub-body. O(N + captures).
#[must_use]
pub fn declarations(b: &Body, subs: &[u32]) -> Vec<u32> {
    let mut through_capture = hd_base::HashSet::default();
    for i in (0..b.len()).filter(|&i| b.tags[i] == Tag::Closure) {
        let rec = b.record(b.data[i][1]);
        let (start, len) = (rec[0] as usize, rec[1] as usize);
        for l in &b.cap_local[start..start + len] {
            through_capture.insert((b.data[i][0], l.raw()));
        }
    }
    let mut out = vec![NONE; b.local_ty.len()];
    for (i, &sub) in subs.iter().enumerate() {
        if let Some((l, true)) = b.stored_local(i)
            && out[l.idx()] == NONE
            && b.local_flags[l.idx()] & local_flags::PARAM == 0
            && !through_capture.contains(&(sub, l.raw()))
        {
            out[l.idx()] = u32_of(i);
        }
    }
    out
}

/// One `Box` per cell of a sub-body (owner decision 1 of #2172, "a shared
/// local's box is made at scope entry on every path, carrying its kind",
/// where a local's scope starts at its declaration), as Swift's SIL
/// generation puts `alloc_box` where the `var` is declared, after
/// an early return before it (`swiftc -emit-silgen`): in the innermost
/// block holding its local's declaration and every use, right before the
/// first statement of that block holding one, and a parameter's at its
/// sub-body's root. A shared capture's cell arrives in the environment
/// and gets none; a capture held by value whose sub-body's own closures
/// share it gets its box at that sub-body's root, as a parameter does.
/// `box_word::ZERO` is set when a return, break, continue or await may
/// run between the box and the declaration, or a conditional block
/// between them can be skipped. Unconditional
/// scope/provider/reference wrappers do not require clearing. One [`Nest`]
/// and preorder prefixes give O(N + rows) work,
/// O(1) a row; two walks of the uses, a raise only climbs.
pub(crate) fn boxes(b: &Body, topo: &Topology, edits: &mut splice::Tables) {
    if b.storage.is_empty() {
        return;
    }
    let decl = declarations(b, &topo.sub);
    let recursive = RecursiveBindings::new(b);
    let mut by_value = hd_base::HashSet::default();
    for i in (0..b.len()).filter(|&i| b.tags[i] == Tag::Closure) {
        for (l, shared) in captures(b, i, &recursive) {
            if !shared {
                by_value.insert((b.data[i][0] as usize, l.idx()));
            }
        }
    }
    let mut param_sub = vec![0; b.local_ty.len()];
    for s in 1..b.sub_params.len() {
        for &l in b.sub_param_locals(s) {
            param_sub[l as usize] = s;
        }
    }
    let nest = Nest::new(b, topo);
    let mut leaves = vec![0u32];
    let mut conditional = vec![0u32; b.len()];
    for &x in nest.preorder() {
        let i = x as usize;
        if !topo.is_root[i] {
            let parent = if b.tags[i] == Tag::Block {
                topo.owner[i]
            } else {
                topo.blk[i]
            };
            let p = parent as usize;
            // Only these edges enter their block on every normal path.
            let always = match b.tags[p] {
                Tag::Scope | Tag::RefDyn => b.data[p][0] == x,
                Tag::With => b.data[p][1] == x,
                _ => false,
            };
            conditional[i] = conditional[p] + u32::from(b.tags[i] == Tag::Block && !always);
        }
        let leaves_block = matches!(
            b.tags[x as usize],
            Tag::Return | Tag::Break | Tag::Continue | Tag::Await | Tag::AwaitValue | Tag::AwaitAll
        );
        leaves.push(leaves[leaves.len() - 1] + u32::from(leaves_block));
    }
    // Each declared cell's block: its declaration's, raised to hold every
    // use in its sub-body (a match arm's body reads a binding its pattern
    // block stores). Scoping keeps each raise to the few blocks of one
    // statement, and a block only rises: O(uses), each an interval test.
    let mut at = vec![NONE; b.local_ty.len()];
    for &(_, l, _) in &b.storage {
        if let Some(&d) = decl.get(l.idx()).filter(|&&d| d != NONE) {
            at[l.idx()] = topo.blk[d as usize];
        }
    }
    // A Drop accepts an absent cell. It must not hoist allocation outside
    // the branch or loop iteration that starts the binding's lifetime.
    let uses = |f: &mut dyn FnMut(usize, usize)| {
        for i in 0..b.len() {
            match b.tags[i] {
                Tag::Read | Tag::Store | Tag::Ref | Tag::LoanEnd => {
                    if let Some(l) = b.view(b.data[i][0]).local() {
                        f(i, l as usize);
                    }
                }
                Tag::Closure => {
                    let r = b.record(b.data[i][1]);
                    for c in r[0]..r[0] + r[1] {
                        f(i, b.cap_local[c as usize].idx());
                    }
                }
                _ => {}
            }
        }
    };
    let ours =
        |at: &[u32], i: usize, l: usize| at[l] != NONE && topo.sub[i] == topo.sub[decl[l] as usize];
    uses(&mut |i, l| {
        while ours(&at, i, l)
            && !topo.is_root[at[l] as usize]
            && nest.child_above(at[l], u32_of(i)).is_none()
        {
            at[l] = topo.blk[topo.owner[at[l] as usize] as usize];
        }
    });
    // The first statement of that block holding the declaration or a use,
    // by preorder number and position: the box stands right before it.
    let mut first = vec![(NONE, 0); b.local_ty.len()];
    uses(&mut |i, l| {
        if ours(&at, i, l)
            && let Some(k) = nest.child_above(at[l], u32_of(i))
        {
            first[l] = first[l].min((nest.entry(k), topo.pos[k as usize]));
        }
    });
    for &(s, l, kind) in &b.storage {
        let (s, li, word) = (s.idx(), l.idx(), kind as u32);
        let (blk, pos, word) = if b.local_flags[li] & local_flags::PARAM != 0 {
            if param_sub[li] != s {
                continue;
            }
            (b.sub_root[s], 0, word)
        } else if s != 0 && by_value.contains(&(s, li)) {
            (b.sub_root[s], 0, word)
        } else {
            let d = decl[li];
            if d == NONE || topo.sub[d as usize] as usize != s {
                continue;
            }
            let (blk, (from, pos)) = (at[li], first[li]);
            let (from, to) = (from as usize, nest.entry(d) as usize);
            let skipped = conditional[d as usize] > conditional[blk as usize];
            let zero = if skipped || leaves[to] > leaves[from] {
                box_word::ZERO
            } else {
                0
            };
            (blk, pos, word | zero)
        };
        edits.insert(
            blk,
            pos,
            Tag::Box,
            [l.raw(), word],
            Ty::VOID,
            b.syn[blk as usize],
        );
    }
}

/// `b`'s final rows (`docs/future-work/INSTANCE_TIR.md` at 421bcec83 step 7a), from
/// collection's choices for the instances that emit its sub-bodies:
/// `args`, each sub-body's `Ref`s passed by value (§23.40), and `counted`,
/// the root's locals an await of no known body takes. A local that only
/// promoted references of a sub-body reach, and that no closure shares,
/// keeps Wasm locals there; a counted local's slot is a cell. The body
/// with those rows and its promoted `Ref`s marked, or `None` when nothing
/// changes. One walk of the body when an argument is promoted, as rustc's
/// `non_ssa_locals` picks each local's backing before codegen.
pub fn settle(b: &Body, args: &[(u16, u32)], counted: &[bool], cx: &dyn OwnCx) -> Option<Body> {
    let mut rows = b.storage.clone();
    let mut kinds = None;
    for r in rows
        .iter_mut()
        .filter(|r| r.0.idx() == 0 && counted.get(r.1.idx()) == Some(&true))
    {
        r.2 = kinds.get_or_insert_with(|| cell_kinds(b))[r.1.idx()];
    }
    if args.is_empty() && rows == b.storage {
        return None;
    }
    let (refs, shared) = census(b, cx, &RecursiveBindings::new(b), &b.inst_subs(), |_| {});
    let mut promoted = hd_base::HashMap::<(usize, usize), u32>::default();
    for &(s, i) in args {
        if let Some(l) = root_of(b, cx, i as usize) {
            *promoted.entry((usize::from(s), l)).or_default() += 1;
        }
    }
    rows.retain(|&(s, l, _)| {
        let p = promoted.get(&(s.idx(), l.idx())).copied().unwrap_or(0);
        p == 0 || shared[l.idx()] || refs[l.idx()] > p
    });
    let mut out = b.clone();
    for &(_, i) in args {
        out.data[i as usize][1] |= ref_word::PROMOTED;
    }
    // Each `Box` takes its row's final kind, none for a dropped row: one
    // walk, as the clone's (rows are sorted by sub-body and local).
    let subs = out.inst_subs();
    for i in (0..out.len()).filter(|&i| out.tags[i] == Tag::Box) {
        let key = (subs[i], out.data[i][0]);
        let kind = rows
            .binary_search_by_key(&key, |r| (r.0.raw(), r.1.raw()))
            .map_or(box_word::KIND, |k| rows[k].2 as u32);
        out.data[i][1] = kind | (out.data[i][1] & box_word::ZERO);
    }
    out.storage = rows;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{BodyKind, local_flags, place};
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_types::Ty;

    fn recursive_body(width: usize) -> Body {
        let mut b = Body::new(DefId::from_raw(1), BodyKind::Fn);
        for l in 0..width {
            let l = crate::ir::u32_of(l);
            let syn = NodeIdx::from_raw(l);
            b.local_ty.push(Ty::VOID);
            b.local_name.push(Symbol::from_raw(0));
            b.local_syn.push(syn);
            b.local_flags.push(local_flags::SHORT);
            b.cap_local.push(LocalId::from_raw(l));
            b.cap_mode.push(CaptureMode::Shared);
            let at = crate::ir::u32_of(b.extra.len());
            b.extra.extend([2, l, 1]);
            b.tags.push(Tag::Closure);
            b.data.push([0, at]);
            b.ty.push(Ty::VOID);
            b.syn.push(syn);
        }
        b
    }

    #[test]
    fn recursive_capture_modes_preserve_addressed_and_mutable_cells() {
        let mut b = recursive_body(4);
        // A mutable binding and an explicitly addressed immutable binding
        // keep the ordinary shared-cell representation.
        b.local_flags[1] = 0;
        b.tags.push(Tag::Ref);
        b.data.push([place::BARE_LOCAL | 2, 0]);
        b.ty.push(Ty::VOID);
        b.syn.push(NodeIdx::NONE);
        let index = RecursiveBindings::new(&b);
        for ci in 0..4 {
            assert_eq!(index.own[ci], index.self_local(ci));
        }
        for mode in [CaptureMode::Shared, CaptureMode::Frame] {
            assert_eq!(
                index.capture_mode(LocalId::from_raw(0), mode),
                CaptureMode::Copy
            );
            assert_eq!(index.capture_mode(LocalId::from_raw(1), mode), mode);
            assert_eq!(index.capture_mode(LocalId::from_raw(2), mode), mode);
        }
        assert_eq!(
            index.capture_mode(LocalId::from_raw(0), CaptureMode::Move),
            CaptureMode::Move
        );
        assert_eq!(captures(&b, 0, &index).count(), 0);
        assert_eq!(
            captures(&b, 1, &index).collect::<Vec<_>>(),
            [(LocalId::from_raw(1), true)]
        );
        assert_eq!(
            captures(&b, 2, &index).collect::<Vec<_>>(),
            [(LocalId::from_raw(2), true)]
        );
        // An eliminated closure's retained cell is still addressable even
        // after its executable Ref has vanished.
        b.inlined.shared.push((SubId::from_raw(0), 3));
        let index = RecursiveBindings::new(&b);
        assert_eq!(index.self_local(3), None);
        assert_eq!(
            index.capture_mode(LocalId::from_raw(3), CaptureMode::Shared),
            CaptureMode::Shared
        );
    }

    /// Counts its reference-type queries: one per unpromoted `Ref`.
    struct Counting(std::cell::Cell<usize>);
    crate::own::test_cx::own_cx!(
        Counting,
        [temporary_owner_name, parts],
        lent = [pass, pass_value, may_write, holds_coll],
        {
            fn reference_target(&self, _: Ty) -> Option<Ty> {
                self.0.set(self.0.get() + 1);
                None
            }
            fn counted(&self, _: Ty) -> bool {
                false
            }

            fn received(&self, _: DefId, _: usize, _: usize) -> crate::own::Pass {
                crate::own::Pass::Owned
            }
        }
    );

    /// `n` cell locals, each referenced once by a call's argument.
    fn referenced_calls(n: u32) -> Body {
        use crate::ir::{Callee, Place, Providers, TirBuilder};
        let (mut tb, none) = (
            TirBuilder::new(DefId::from_raw(1), BodyKind::Fn),
            NodeIdx::NONE,
        );
        let blk = tb.open_block();
        let callee = Callee::Item {
            def: DefId::from_raw(2),
            targs: hd_types::TyList::EMPTY,
        };
        for _ in 0..n {
            let l = tb.local(Ty::I32, Symbol::from_raw(0), local_flags::PARAM, none);
            let p = tb.place(&Place::local(l));
            let r = tb.emit(Tag::Ref, p, ref_word::LOCAL, Ty::VOID, none);
            tb.call(&callee, &[r], Providers::None, Ty::VOID, none);
        }
        let root = tb.close_block(blk, None, Ty::VOID, none);
        let mut b = tb.finish(root, &[]).expect("a verified body");
        b.storage = (0..n)
            .map(|l| (SubId::from_raw(0), LocalId::from_raw(l), Storage::Cell))
            .collect();
        b
    }

    /// An initializer's `&e`s make static cells, found in one walk of its
    /// instructions; every cell of a handle body is static, and no other
    /// body's.
    #[test]
    fn cell_kinds_take_one_walk_of_an_initializer() {
        use crate::ir::flow::work::measure;
        for n in [100, 1_000] {
            let mut b = referenced_calls(n);
            let kinds = |kind| vec![kind; n as usize];
            assert_eq!(measure(|| cell_kinds(&b)), (kinds(Storage::Cell), 0));
            b.kind = BodyKind::Handle;
            assert_eq!(measure(|| cell_kinds(&b)), (kinds(Storage::Static), 0));
            b.kind = BodyKind::Init;
            assert_eq!(
                measure(|| cell_kinds(&b)),
                (kinds(Storage::Static), b.len())
            );
        }
    }

    /// A counted slot that settle turns into a cell takes the kind the
    /// storage pass gives a cell: static data in an initializer.
    #[test]
    fn settle_gives_a_counted_slot_its_cell_kind() {
        let mut b = referenced_calls(2);
        b.kind = BodyKind::Init;
        for r in &mut b.storage {
            r.2 = Storage::Slot;
        }
        let b = boxed(b);
        assert_eq!(box_words(&b), [0, 0]);
        let cx = Counting(std::cell::Cell::new(0));
        let out = settle(&b, &[], &[true, false], &cx).expect("a changed body");
        let kinds: Vec<Storage> = out.storage.iter().map(|r| r.2).collect();
        assert_eq!(kinds, [Storage::Static, Storage::Slot]);
        assert_eq!(box_words(&out), [Storage::Static as u32, 0]);
    }

    /// `b` with the `Box` statements of its cells.
    fn boxed(mut b: Body) -> Body {
        let topo = Topology::new(&b);
        let mut edits = splice::Tables::default();
        boxes(&b, &topo, &mut edits);
        splice::apply(&mut b, &topo, &mut edits).expect("boxes");
        b
    }

    /// Each `Box`'s word, by its local.
    fn box_words(b: &Body) -> Vec<u32> {
        let mut out: Vec<_> = (0..b.len())
            .filter(|&i| b.tags[i] == Tag::Box)
            .map(|i| b.data[i])
            .collect();
        hd_base::SliceSort::sort_stable(&mut out[..]);
        out.into_iter().map(|[_, w]| w).collect()
    }

    #[test]
    fn settle_drops_promoted_rows_in_linear_work() {
        for n in [100, 1_000] {
            let b = boxed(referenced_calls(n));
            let cx = Counting(std::cell::Cell::new(0));
            // Every other call passes its argument by value.
            let args: Vec<(u16, u32)> = (0..b.len())
                .filter(|&i| b.tags[i] == Tag::Call)
                .map(|i| b.call_args(i)[0])
                .filter(|&r| b.data[r as usize][0] & 1 == 0)
                .map(|r| (0, r))
                .collect();
            let out = settle(&b, &args, &[], &cx).expect("a changed body");
            let kept: Vec<u32> = out.storage.iter().map(|r| r.1.raw()).collect();
            assert_eq!(kept, (0..n).filter(|l| l & 1 == 1).collect::<Vec<_>>());
            // A dropped row's `Box` names no cell.
            let words = (0..n).map(|l| if l & 1 == 1 { 1 } else { box_word::KIND });
            assert_eq!(box_words(&out), words.collect::<Vec<_>>());
            let marked = (0..b.len())
                .filter(|&i| b.tags[i] == Tag::Ref && out.data[i][1] & ref_word::PROMOTED != 0);
            assert_eq!(marked.count(), n as usize / 2);
            // One type query per `Ref` in the census, one per argument.
            assert_eq!(cx.0.get(), n as usize * 3 / 2);
            assert!(settle(&b, &[], &[], &cx).is_none());
        }
    }

    #[test]
    fn recursive_capture_census_counts_linear_work() {
        for width in [100, 1_000] {
            let b = recursive_body(width);
            let (index, work) = crate::ir::flow::work::measure(|| RecursiveBindings::new(&b));
            assert_eq!(work, 4 * width);
            for l in 0..width {
                assert_eq!(
                    index
                        .capture_mode(LocalId::from_raw(crate::ir::u32_of(l)), CaptureMode::Shared),
                    CaptureMode::Copy
                );
            }
        }
    }

    #[test]
    fn storage_indexes_closures_and_resets_only_copied_captures() {
        use crate::ir::TirBuilder;
        let mut costs = Vec::new();
        for width in [100, 1_000] {
            let mut tb = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
            let none = NodeIdx::NONE;
            let outer = tb.open_block();
            let locals: Vec<_> = (0..width + 2)
                .map(|_| tb.local(Ty::I32, Symbol::NONE, local_flags::PARAM, none))
                .collect();
            let mut modes = Vec::new();
            for i in 0..width {
                let sub = tb.open_sub(&[]);
                let inner = tb.open_block();
                let root = tb.close_block(inner, None, Ty::VOID, none);
                tb.capture(sub, locals[0]);
                tb.capture(sub, locals[1]);
                tb.close_sub(sub, root, Ty(43), none);
                modes.push(if i % 2 == 0 {
                    CaptureMode::Shared
                } else {
                    CaptureMode::Copy
                });
                modes.push(CaptureMode::Shared);
            }
            let root = tb.close_block(outer, None, Ty::VOID, none);
            let mut b = tb.finish(root, &modes).unwrap();
            let topo = Topology::new(&b);
            let cx = Counting(std::cell::Cell::new(0));
            let expected: Vec<_> = (0..=width)
                .flat_map(|s| {
                    [0, 1].into_iter().filter_map(move |l| {
                        (s == 0 || s % 2 == 1 || l == 1).then_some((
                            SubId::from_raw(crate::ir::u32_of(s)),
                            LocalId::from_raw(l),
                            Storage::Cell,
                        ))
                    })
                })
                .collect();
            // The recursive-binding census: locals, two instruction walks
            // and the captures it reads ([`RecursiveBindings::new`]).
            let census = b.local_ty.len() + 2 * b.len() + b.cap_local.len();
            for framed in [false, true] {
                let ((), work) = crate::ir::flow::work::measure(|| run(&mut b, &topo, &cx, framed));
                assert_eq!(b.storage, expected);
                assert!(work <= 12 * width + 16 + census, "{width} closures: {work}");
                if !framed {
                    costs.push(work);
                }
            }
            b.cap_mode.fill(CaptureMode::Copy);
            run(&mut b, &topo, &cx, false);
            assert!(b.storage.is_empty());
        }
        assert!(costs[1] <= 10 * costs[0]);
    }
}
