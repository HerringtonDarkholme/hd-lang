//! One derivation of which reads borrow
//! (`docs/compiler/ownership.md#ownership-per-instance`, "The One Place Each Count
//! Is Decided"), from the four facts of a value: its source is owned or
//! lent, each use consumes or lends, its last use on each path, and whether
//! its source may change while it lives.
//!
//! A read borrows when its value only lends and nothing changes its source
//! while it lives. A value lives from its read to its last use on each path,
//! which one backward walk finds, so a write on a path the value is dead on
//! stops nothing. The walk records what each live value crosses. A `Drop` of
//! a place the read's source goes through is not yet a change: it goes when
//! that place turns out to own nothing. Those conditions are solved after
//! the walk, from everything borrowing down to what really holds, so no
//! decision depends on the order the reads are met in.
//!
//! A **binding** is a local whose one `Store` is of a read that borrows: it
//! owns nothing, so its `Drop`s go and it leaves the exit set, and its reads
//! lead on to what it holds. A read through a binding that owns its value has
//! the binding as its source. A parameter its caller keeps stays unowned while
//! no read of it keeps a count. A read whose reader needs a count, and that
//! could move, moves rather than borrow: the count then costs nothing.
//!
//! Nothing is spliced here: the `Drop`s that go are edits for the pipeline's one
//! rebuild, and the move pass after this reads the body with them still in place.

use super::OwnCx;
use crate::ir::{Body, NONE, Ref, Tag, ref_word};

/// For each local reference, the one direct call it reaches through
/// same-value coercions, or NONE. Its result holds no local reference,
/// so the address dies with the call; every other use is a Drop.
/// Counted-reference results own their referents independently.
///
/// One shared def-use proof, not one bounded alias walk per reference.
/// Seed values used by one call, then propagate backwards through same-value
/// coercions. Each value enters the worklist at most once, so width and
/// coercion depth cost O(instructions + operands), without native recursion.
pub(crate) fn local_lending_calls(
    b: &Body,
    cx: &dyn OwnCx,
    counts: &[u32],
    last: &[u32],
) -> Vec<u32> {
    let visit = || crate::ir::flow::charge(1);
    let mut calls = vec![NONE; b.len()];
    let mut work = Vec::new();
    for v in 0..b.len() {
        visit();
        let u = last[v] as usize;
        if counts[v] == 1
            && b.tags.get(u) == Some(&Tag::Call)
            && (!cx.holds_ref(b.ty[u]) || cx.counted_refs_only(b.ty[u]))
        {
            calls[v] = last[v];
            work.push(v);
        }
    }
    while let Some(v) = work.pop() {
        visit();
        if b.same_value_coercion(v)
            && let Some(source) = Ref(b.data[v][0]).as_inst()
        {
            let source = source.0 as usize;
            if counts[source] == 1 && last[source] as usize == v && calls[source] == NONE {
                calls[source] = calls[v];
                work.push(source);
            }
        }
    }
    for (v, call) in calls.iter_mut().enumerate() {
        visit();
        if b.tags[v] != Tag::Ref || b.data[v][1] & ref_word::LOCAL == 0 {
            *call = NONE;
        }
    }
    calls
}

#[cfg(test)]
mod lending_tests {
    use super::*;

    use crate::ir::{BodyKind, ReadMode, local_flags, u32_of};

    use hd_base::DefId;
    use hd_types::Ty;

    #[test]
    fn parameter_join_queries_bound_width_and_depth_without_recursion() {
        let mut per_chain = 0;
        for width in [1, 1000] {
            let mut b = Body::new(DefId::from_raw(4), BodyKind::Fn);
            b.local_flags = vec![local_flags::PARAM; 2];
            let mut work = 0;
            for _ in 0..width {
                let mut value = u32_of(b.len());
                b.tags.push(Tag::Read);
                b.data
                    .push([crate::ir::place::BARE_LOCAL, ReadMode::Copy as u32]);
                b.ty.push(Ty::STRING);
                for _ in 0..20 {
                    let left = u32_of(b.len());
                    b.tags.push(Tag::Block);
                    b.data.push([0, value]);
                    b.ty.push(Ty::STRING);
                    let read = u32_of(b.len());
                    b.tags.push(Tag::Read);
                    b.data
                        .push([crate::ir::place::BARE_LOCAL | 1, ReadMode::Copy as u32]);
                    b.ty.push(Ty::STRING);
                    let right = u32_of(b.len());
                    b.tags.push(Tag::Block);
                    b.data.push([0, read]);
                    b.ty.push(Ty::STRING);
                    let arms = u32_of(b.extra.len());
                    b.extra.extend([2, left, right]);
                    value = u32_of(b.len());
                    b.tags.push(Tag::If);
                    b.data.push([0, arms]);
                    b.ty.push(Ty::STRING);
                    let mut visits = 0;
                    let _ = b.parameter_join_with(value, |_| {
                        visits += 1;
                        true
                    });
                    assert!(visits <= 16);
                    work += visits;
                }
                for _ in 0..20 {
                    let coercion = u32_of(b.extra.len());
                    b.extra
                        .extend([2, crate::ir::Coercion::Identity as u32, NONE]);
                    let next = u32_of(b.len());
                    b.tags.push(Tag::Coerce);
                    b.data.push([value, coercion]);
                    b.ty.push(Ty::STRING);
                    value = next;
                    let mut visits = 0;
                    let _ = b.parameter_join_with(value, |_| {
                        visits += 1;
                        true
                    });
                    assert!(visits <= 32);
                    work += visits;
                }
            }
            if width == 1 {
                per_chain = work;
            }
            assert_eq!(work, width * per_chain);
        }
    }
}
