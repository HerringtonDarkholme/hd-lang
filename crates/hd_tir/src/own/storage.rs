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

use super::OwnCx;
use crate::ir::{
    Body, BodyKind, CaptureMode, NONE, Root, Storage, Tag, box_word, local_flags, ref_word, u32_of,
};
use hd_base::LocalId;

/// The local `Ref` `i` of `b` takes a reference to the storage of, or to
/// a field or variant payload path of.
fn field_ref(b: &Body, i: usize) -> Option<usize> {
    (b.tags[i] == Tag::Ref)
        .then(|| b.local_in_place(b.data[i][0]))?
        .map(LocalId::idx)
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
            let place = b.view(b.data[i][0]);
            crate::ir::flow::charge((place.to - place.from) as usize);
            if let Root::Local(l) = place.root
                && place.in_place(b)
            {
                addressed[l as usize] = true;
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
    use hd_base::SubId;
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
}
