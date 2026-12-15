//! A body's capture facts recomputed from what is left of it
//! ([`settle_captures`]), once inlining and dead code elimination have
//! removed closures: `cap_local`/`cap_mode`, the logical shared rows
//! ([`crate::ir::Inlined::shared`]) and the `CAPTURED` and
//! `CAPTURED_ASSIGNED` local flags.
//!
//! LLVM promotes an alloca (SROA, mem2reg) from the uses the alloca still
//! has, never from a call the inliner removed. Here a local's capture
//! facts come from the live `Closure` instructions, the `Ref`s and
//! `RefDyn`s still in the body, and the run-time loans on its cell: a fact
//! no remaining use needs goes, so the ownership passes and the provers
//! treat the local as any other (#3018).

use hd_base::{HashMap, HashSet};

use crate::ir::{Body, NONE, Op, Tag, Topology, Word, loan_word, local_flags, slots, u32_of};

/// Recomputes `b`'s capture facts from its remaining instructions:
///
/// 1. `cap_local`/`cap_mode` keep only the rows of live `Closure`s and of
///    the logical shared rows that stay.
/// 2. A logical shared row (a shared capture whose closure inlining
///    removed) stays while its local's cell is still observable: a live
///    closure captures the local, or a run-time loan on the cell may meet
///    another access of the local ([`observed_cells`]); the cell then
///    keeps its `borrow-conflict` checks (`ref.excl.alias.shared-variable`).
///    Otherwise every access is in this body and nothing checks against
///    the cell, so the local needs none.
/// 3. A local no closure captures and no `Ref` or `RefDyn` reaches loses
///    `CAPTURED` and `CAPTURED_ASSIGNED`; a write the closure made is then
///    a mutation (`MUTATED`), as the checker marks a later write of an
///    uncaptured local. A remaining `Ref` keeps the flags the checker set
///    for it.
///
/// Idempotent. Cost: O(instructions + operand words + capture rows +
/// locals); a logical row no live closure covers adds the loan test
/// ([`observed_cells`]).
pub fn settle_captures(b: &mut Body) {
    let n = b.len();
    let locals = b.local_ty.len();
    work!(n + locals + b.cap_local.len());
    let mut live = vec![false; locals];
    for i in (0..n).filter(|&i| b.tags[i] == Tag::Closure) {
        work!(1);
        for l in captured_by(b, i) {
            live[l.idx()] = true;
        }
    }
    let mut candidates = vec![false; locals];
    let mut any = false;
    for &(_, c) in &b.inlined.shared {
        let l = b.cap_local[c as usize].idx();
        candidates[l] = !live[l];
        any |= !live[l];
    }
    let observed = if any {
        observed_cells(b, &candidates)
    } else {
        candidates
    };
    let kept = |l: usize| live[l] || observed[l];
    // Live closures' spans, each once, then the logical rows that stay.
    let old_locals = std::mem::take(&mut b.cap_local);
    let old_modes = std::mem::take(&mut b.cap_mode);
    let mut spans = HashMap::default();
    let mut records = HashSet::default();
    for i in (0..n).filter(|&i| b.tags[i] == Tag::Closure) {
        work!(1);
        let record = b.data[i][1];
        if !records.insert(record) {
            continue;
        }
        let cap = b.record(record);
        let key = (cap[0], cap[1]);
        let next = *spans.entry(key).or_insert_with(|| {
            let next = u32_of(b.cap_local.len());
            let range = key.0 as usize..(key.0 + key.1) as usize;
            b.cap_local.extend_from_slice(&old_locals[range.clone()]);
            b.cap_mode.extend_from_slice(&old_modes[range]);
            next
        });
        b.extra[record as usize + 1] = next;
    }
    let mut seen = HashSet::default();
    for (sub, c) in std::mem::take(&mut b.inlined.shared) {
        work!(1);
        let l = old_locals[c as usize];
        if !kept(l.idx()) || !seen.insert((sub, l)) {
            continue;
        }
        b.inlined.shared.push((sub, u32_of(b.cap_local.len())));
        b.cap_local.push(l);
        b.cap_mode.push(old_modes[c as usize]);
    }
    let reached = capture_exposure(b);
    for (l, flags) in b.local_flags.iter_mut().enumerate() {
        if reached[l] {
            continue;
        }
        if *flags & local_flags::CAPTURED_ASSIGNED != 0 {
            *flags |= local_flags::MUTATED;
        }
        *flags &= !(local_flags::CAPTURED | local_flags::CAPTURED_ASSIGNED);
    }
}

/// Remaining routes by which storage is visible outside its own scalar uses.
/// These are observations of current TIR, independent of stale checker flags.
/// Shared exposure census used by capture settling and constant-field proofs.
#[must_use]
fn capture_exposure(b: &Body) -> Vec<bool> {
    capture_exposure_with_work(b, &mut || {
        work!(1);
    })
}

/// O(rows + locals + capture rows + distinct `RefDyn` member-record words).
/// The callback counts that work. Shared `RefDyn` blocks scan their record once.
#[must_use]
pub(crate) fn capture_exposure_with_work(b: &Body, visit: &mut impl FnMut()) -> Vec<bool> {
    exposure_routes(b, visit).0
}

/// A borrow through a reference stored in a local addresses its referent.
/// Unlike capture settling, a write to the enclosing slot cannot be
/// observed that way. Closures and dynamic borrows remain conservative.
#[must_use]
pub fn storage_exposure(b: &Body, visit: &mut impl FnMut()) -> Vec<bool> {
    let mut seen = HashSet::default();
    exposure(b, visit, |word| {
        if !seen.insert(word) {
            return None;
        }
        b.local_in_place(word).map(hd_base::LocalId::raw)
    })
    .0
}

/// [`capture_exposure_with_work`], and per local the one `Ref` row that is
/// its only route, or `NONE`: a local lent once, to one call, whose
/// fields its caller still knows up to that lend
/// ([`crate::ir::FieldStores::lent_fields`]).
pub(crate) fn exposure_routes(b: &Body, visit: &mut impl FnMut()) -> (Vec<bool>, Vec<u32>) {
    exposure(b, visit, |word| b.view(word).local())
}

fn exposure(
    b: &Body,
    visit: &mut impl FnMut(),
    mut root: impl FnMut(u32) -> Option<u32>,
) -> (Vec<bool>, Vec<u32>) {
    let mut routes = vec![false; b.local_ty.len()];
    let mut only_ref = vec![NONE; b.local_ty.len()];
    for _ in &b.local_ty {
        visit();
    }
    for l in &b.cap_local {
        visit();
        routes[l.idx()] = true;
    }
    let mut dynamic_records = HashSet::default();
    for i in 0..b.len() {
        visit();
        if b.tags[i] == Tag::Ref {
            if let Some(l) = root(b.data[i][0]) {
                let l = l as usize;
                only_ref[l] = if routes[l] { u32::MAX - 1 } else { u32_of(i) };
                routes[l] = true;
            }
        } else if b.tags[i] == Tag::RefDyn {
            let blk = b.data[i][0] as usize;
            if b.tags.get(blk) != Some(&Tag::Block) {
                continue;
            }
            let record = b.data[blk][0];
            if !dynamic_records.insert(record) {
                continue;
            }
            for &x in b.record(record) {
                visit();
                let x = x as usize;
                if b.tags.get(x) == Some(&Tag::Read)
                    && let Some(l) = b.view(b.data[x][0]).local()
                {
                    routes[l as usize] = true;
                    only_ref[l as usize] = u32::MAX - 1;
                }
            }
        }
    }
    for l in &b.cap_local {
        only_ref[l.idx()] = NONE;
    }
    for x in &mut only_ref {
        if *x == u32::MAX - 1 {
            *x = NONE;
        }
    }
    (routes, only_ref)
}

/// The locals closure `i` captures.
fn captured_by(b: &Body, i: usize) -> &[hd_base::LocalId] {
    let cap = b.record(b.data[i][1]);
    let (start, len) = (cap[0] as usize, cap[1] as usize);
    &b.cap_local[start..start + len]
}

/// Of the `candidates`, the locals whose cell a run-time loan may observe:
/// a `LoanBegin` whose site reaches the local, and in the loan's range
/// another instruction that reaches it too. The range is the link pass's
/// (`own::pointer::kept_loans`): from the site to the loan's last
/// `LoanClose`, or the body's end with none, widened to each enclosing
/// loop the loan may outlive into its next round, there counting the site
/// itself. An instruction reaches a local through a place rooted at it or
/// a value read from it (a `Ref`'s value is the loan itself, so uses
/// through it reach the referent, not the variable); one reaching two
/// candidates marks both. Conservative: a shared loan and a read count as
/// a conflict too.
///
/// Cost: O(instructions + operand words) for the reaches, one topology,
/// and per loan its enclosing loops and O(log accesses).
fn observed_cells(b: &Body, candidates: &[bool]) -> Vec<bool> {
    let n = b.len();
    let mut observed = vec![false; candidates.len()];
    if !b.tags.contains(&Tag::LoanBegin) {
        return observed;
    }
    // The candidate each instruction reaches, and the one each value
    // carries (`NONE` for a `Ref`'s, the loan's own pointer).
    let mut touched = vec![NONE; n];
    let mut carried = vec![NONE; n];
    let mut accesses: Vec<Vec<u32>> = vec![Vec::new(); candidates.len()];
    for i in 0..n {
        let tag = b.tags[i];
        if matches!(
            tag,
            Tag::LoanBegin
                | Tag::LoanClose
                | Tag::LoanEnd
                | Tag::OwnLoans
                | Tag::FlagSet
                | Tag::FlagClear
        ) {
            continue;
        }
        let mut at = NONE;
        let mut note = |l: u32| {
            if at == NONE {
                at = l;
            } else if at != l {
                observed[at as usize] = true;
                observed[l as usize] = true;
            }
        };
        let (a, w) = tag.operands();
        for (op, word) in [(a, b.data[i][0]), (w, b.data[i][1])] {
            work!(1);
            if op == Op::Place
                && word != NONE
                && let Some(l) = b.view(word).local()
                && candidates[l as usize]
            {
                note(l);
            }
        }
        slots(b, i, |_, v, word| {
            work!(1);
            if matches!(word, Word::Value(_) | Word::Provider | Word::ProviderRef)
                && let Some(&l) = carried.get(v as usize)
                && l != NONE
            {
                note(l);
            }
        });
        if at != NONE {
            touched[i] = at;
            accesses[at as usize].push(u32_of(i));
            if !matches!(tag, Tag::Ref | Tag::RefDyn) {
                carried[i] = at;
            }
        }
    }
    // Each loan's first and last close, by its `LoanBegin`.
    let mut closes: HashMap<u32, (u32, u32)> = HashMap::default();
    for i in (0..n).filter(|&i| b.tags[i] == Tag::LoanClose) {
        let at = u32_of(i);
        let e = closes.entry(b.data[i][0]).or_insert((at, at));
        *e = (e.0.min(at), e.1.max(at));
    }
    let topo = Topology::new(b);
    for i in (0..n).filter(|&i| b.tags[i] == Tag::LoanBegin) {
        work!(1);
        let [site, word] = b.data[i];
        // An activation acts on its site's own loan, ranged there.
        let Some(&l) = touched.get(site as usize) else {
            continue;
        };
        if word & loan_word::ACTIVATE != 0 || l == NONE || observed[l as usize] {
            continue;
        }
        let (first, last) = closes.get(&u32_of(i)).copied().unwrap_or((NONE, NONE));
        let (lo, hi) = loan_range(&topo, site, first, last, u32_of(n));
        let at = &accesses[l as usize];
        let from = at.partition_point(|&p| p < lo);
        let to = at.partition_point(|&p| p < hi);
        // The site meets its own loan only in a later round of a loop.
        if at[from..to].iter().any(|&p| p != site || lo < site) {
            observed[l as usize] = true;
        }
    }
    observed
}

/// The positions `[lo, hi)` a loan taken at `site` may be live in: from
/// the site to its last close (`first`, `last`; `NONE` for none: to the
/// body's end `n`), widened to each loop around the site that the loan may
/// outlive into a next round: a close past the loop's end, or one before
/// the site, which only a back edge reaches.
fn loan_range(topo: &Topology, site: u32, first: u32, last: u32, n: u32) -> (u32, u32) {
    let mut lo = site;
    let mut hi = if last == NONE { n } else { last + 1 };
    let around = first != NONE && first < site;
    let mut l = topo.loop_of[site as usize];
    while l != NONE {
        work!(1);
        if hi > l || around {
            lo = lo.min(topo.first[l as usize]);
            hi = hi.max(l + 1);
        }
        l = topo.loop_of[l as usize];
    }
    (lo, hi)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::settle_captures;
    use crate::inline::inline_local_closures;
    use crate::ir::{
        Body, BodyKind, CaptureMode, NONE, Place, Ref, Tag, TirBuilder, loan_word, local_flags,
        ref_word, u32_of, verify_structure,
    };
    use crate::measurements;
    use hd_base::{DefId, LocalId, NodeIdx, Symbol};
    use hd_types::Ty;

    const CAPTURED: u16 = local_flags::CAPTURED | local_flags::CAPTURED_ASSIGNED;
    const N: NodeIdx = NodeIdx::from_raw(1);
    const FN: Ty = Ty(1_000_000);

    /// The parts of [`body`]: what precedes the literal's call, and
    /// whether the loan taken there closes after the call (else before).
    #[derive(Clone, Copy, PartialEq)]
    pub(crate) enum Before {
        Nothing,
        /// A `&x` a local keeps: a `Ref` no copy removes.
        Reference,
        /// A `&mut x` with its run-time loan, closed after the call.
        LoanOverCall,
        /// The same loan, closed before the call.
        LoanBeforeCall,
    }

    /// `width` locals `x`, each `let mut x = 1`, then `before`, then a
    /// literal that captures `x` in `mode` (shared: it writes `x = 2`;
    /// copied: it reads `x`), called once, as the checker flags them.
    pub(crate) fn body(width: usize, mode: CaptureMode, before: Before) -> (Body, Vec<LocalId>) {
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let block = b.open_block();
        let mut xs = Vec::new();
        for _ in 0..width {
            let flags = local_flags::READ
                | local_flags::ASSIGNED
                | local_flags::CAPTURED
                | if mode.shares() {
                    local_flags::CAPTURED_ASSIGNED
                } else {
                    0
                };
            let x = b.local(Ty::I32, Symbol::from_raw(0), flags, N);
            xs.push(x);
            let one = b.const_value(Ty::I32, 1);
            b.set(x, one, N);
            let mut close = None;
            if before != Before::Nothing {
                let place = b.place(&Place::local(x));
                let mutable = u32::from(before != Before::Reference);
                let r = b.emit(Tag::Ref, place, ref_word::LOCAL | mutable, Ty::I32, N);
                let holder = b.local(Ty::I32, Symbol::from_raw(0), local_flags::ASSIGNED, N);
                b.set(holder, r, N);
                if before != Before::Reference {
                    let begin = b.emit(Tag::LoanBegin, r.0, loan_word::EXCL, Ty::VOID, N);
                    close = Some(begin);
                }
                if before == Before::LoanBeforeCall {
                    b.emit(Tag::LoanClose, begin_of(close), NONE, Ty::VOID, N);
                    close = None;
                }
            }
            let sub = b.open_sub(&[]);
            let inner = b.open_block();
            b.capture(sub, x);
            let tail = if mode.shares() {
                let two = b.const_value(Ty::I32, 2);
                b.set(x, two, N);
                None
            } else {
                Some(b.get(x, crate::ir::ReadMode::Copy, Ty::I32, N))
            };
            let ty = if mode.shares() { Ty::VOID } else { Ty::I32 };
            let root = b.close_block(inner, tail, ty, N);
            let value = b.close_sub(sub, root, FN, N);
            let args = b.call_args_record(&[], crate::ir::Providers::None);
            b.emit(Tag::CallValue, value.0, args, ty, N);
            if let Some(begin) = close {
                b.emit(Tag::LoanClose, begin.0, NONE, Ty::VOID, N);
            }
        }
        let root = b.close_block(block, None, Ty::VOID, N);
        let body = b.finish(root, &vec![mode; width]).expect("TIR");
        assert!(verify_structure(&body).is_empty());
        (body, xs)
    }

    fn begin_of(r: Option<Ref>) -> u32 {
        r.expect("a loan").0
    }

    fn inline(body: &mut Body) {
        assert_eq!(
            inline_local_closures(body, 16, &crate::inline::EachRow, &|_, _, _| true),
            Ok(true)
        );
        assert!(!body.tags.contains(&Tag::Closure));
        let errors = verify_structure(body);
        assert!(errors.is_empty(), "{errors:?}");
    }

    #[test]
    fn a_shared_capture_inlined_away_keeps_no_cell_or_flags() {
        let (mut body, xs) = body(1, CaptureMode::Shared, Before::Nothing);
        inline(&mut body);
        assert!(body.inlined.shared.is_empty());
        assert!(body.cap_local.is_empty() && body.cap_mode.is_empty());
        let flags = body.local_flags[xs[0].idx()];
        assert_eq!(flags & CAPTURED, 0);
        // The closure's write is now the body's own.
        assert_ne!(flags & local_flags::MUTATED, 0);
    }

    #[test]
    fn a_loan_closed_before_the_copied_write_keeps_no_cell() {
        let (mut body, xs) = body(1, CaptureMode::Shared, Before::LoanBeforeCall);
        inline(&mut body);
        assert!(body.inlined.shared.is_empty());
        // The `Ref` remains: it keeps the flags the checker gave it.
        assert_eq!(body.local_flags[xs[0].idx()] & CAPTURED, CAPTURED);
    }

    #[test]
    fn a_loan_over_the_copied_write_keeps_the_cell() {
        // `ref.excl.alias.shared-variable`: the write the closure made
        // panics `borrow-conflict` against the loan, so the cell stays.
        let (mut body, xs) = body(1, CaptureMode::Shared, Before::LoanOverCall);
        inline(&mut body);
        assert_eq!(body.inlined.shared.len(), 1);
        let (_, c) = body.inlined.shared[0];
        assert_eq!(body.cap_local[c as usize], xs[0]);
        assert_eq!(body.local_flags[xs[0].idx()] & CAPTURED, CAPTURED);
    }

    #[test]
    fn a_remaining_ref_keeps_captured() {
        let (mut body, xs) = body(1, CaptureMode::Copy, Before::Reference);
        inline(&mut body);
        assert!(body.cap_local.is_empty());
        let flags = body.local_flags[xs[0].idx()];
        assert_ne!(flags & local_flags::CAPTURED, 0);
    }

    #[test]
    fn a_live_closure_keeps_its_flags_and_a_dead_ones_go() {
        // Two literals; dead code elimination removed the first's
        // `Closure` (here: its tag), leaving its capture row behind.
        let (mut body, xs) = body(2, CaptureMode::Shared, Before::Nothing);
        let dead = (0..body.len())
            .find(|&i| body.tags[i] == Tag::Closure)
            .expect("a literal");
        let call = (dead..body.len())
            .find(|&i| body.tags[i] == Tag::CallValue)
            .expect("its call");
        for i in [dead, call] {
            body.tags[i] = Tag::Unreachable;
            body.data[i] = [NONE, NONE];
            body.ty[i] = Ty::NEVER;
        }
        settle_captures(&mut body);
        assert_eq!(body.cap_local, [xs[1]]);
        assert_eq!(body.local_flags[xs[0].idx()] & CAPTURED, 0);
        assert_eq!(body.local_flags[xs[1].idx()] & CAPTURED, CAPTURED);
        let errors = verify_structure(&body);
        assert!(errors.is_empty(), "{errors:?}");
    }

    #[test]
    fn counted_settling_is_linear_in_the_body() {
        let mut costs = Vec::new();
        for width in [1000, 10000] {
            let (mut body, _) = body(width, CaptureMode::Shared, Before::LoanBeforeCall);
            inline(&mut body);
            // Rebuild the rows inlining settled, then settle once more.
            let rows = (0..width).map(|k| (hd_base::SubId::from_raw(0), u32_of(k)));
            body.cap_local = (0..width)
                .map(|k| LocalId::from_raw(2 * u32_of(k)))
                .collect();
            body.cap_mode = vec![CaptureMode::Shared; width];
            body.inlined.shared = rows.collect();
            measurements::reset();
            settle_captures(&mut body);
            costs.push((measurements::total(), body.len() + body.local_ty.len()));
            assert!(body.inlined.shared.is_empty());
        }
        let ((small, n_small), (large, n_large)) = (costs[0], costs[1]);
        assert!(small <= 8 * n_small, "{costs:?}");
        assert!(large <= 8 * n_large, "{costs:?}");
        assert!(large <= 11 * small, "{costs:?}");
    }
    #[test]
    fn capture_exposure_uses_current_routes_rather_than_stale_flags() {
        let (mut b, xs) = body(1, CaptureMode::Copy, Before::Nothing);
        assert!(super::capture_exposure(&b)[xs[0].idx()]);
        inline(&mut b);
        assert!(!super::capture_exposure(&b)[xs[0].idx()]);
        b.local_flags[xs[0].idx()] |= local_flags::CAPTURED | local_flags::CAPTURED_ASSIGNED;
        assert!(!super::capture_exposure(&b)[xs[0].idx()]);
        let (mut b, xs) = body(1, CaptureMode::Copy, Before::Reference);
        inline(&mut b);
        assert!(super::capture_exposure(&b)[xs[0].idx()]);
    }

    #[test]
    fn shared_dynamic_reference_records_are_scanned_once() {
        for width in [100, 1000] {
            let mut builder = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
            let root = builder.open_block();
            let local = builder.local(Ty::BOOL, Symbol::NONE, 0, N);
            let truth = builder.const_value(Ty::BOOL, 1);
            builder.set(local, truth, N);
            let read = builder.get(local, crate::ir::ReadMode::Copy, Ty::BOOL, N);
            let root = builder.close_block(root, Some(read), Ty::BOOL, N);
            let mut b = builder.finish(root, &[]).expect("census source");
            // The current root member record is shared by many RefDyns.
            // A census inspects that distinct record once, not width times.
            let root = b.sub_root[0];
            let words = b.record(b.data[root as usize][0]).len();
            for _ in 0..width {
                b.tags.push(Tag::RefDyn);
                b.data.push([root, NONE]);
                b.ty.push(Ty::VOID);
                b.syn.push(NodeIdx::NONE);
            }
            let mut work = 0;
            let exposure = super::capture_exposure_with_work(&b, &mut || {
                work += 1;
            });
            assert!(exposure[local.idx()]);
            let mut storage_work = 0;
            assert!(super::storage_exposure(&b, &mut || storage_work += 1)[local.idx()]);
            assert_eq!(work, storage_work);
            assert_eq!(work, b.len() + b.local_ty.len() + b.cap_local.len() + words);
        }
    }
}
