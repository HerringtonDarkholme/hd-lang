//! What the counts a body states say of the statement they follow. The
//! ownership stage states them (`selfhost/src/own/retains.hd`).

use crate::ir::{Body, NONE, Root, Tag, Topology, u32_of};
use hd_types::Ty;

/// Whether coercion `i` took its source's count: the next statement ends the
/// source's loan where a stated retain would stand.
#[must_use]
pub fn took_source(b: &Body, topo: &Topology, i: usize) -> bool {
    next_after(b, topo, i)
        .is_some_and(|x| b.tags[x as usize] == Tag::LoanEnd && whole_value(b, x, b.data[i][0]))
}

/// The next value/lifetime statement after `i`, skipping its ABI packet;
/// or, past a `&dyn` built from the block `i` ends, the one after that.
/// Only adjacent packets are visited, so all lookups together cost the
/// body's instruction and packet words, with at most one parent step.
fn next_after(b: &Body, topo: &Topology, i: usize) -> Option<u32> {
    // Operation count packets describe their target's ABI action rather
    // than a new value use. counts::run appends them after this plan;
    // producer and verifier must see the same adjacent source cleanup.
    let next = |members: &[u32]| {
        members
            .iter()
            .copied()
            .find(|&x| !crate::ir::count::boundary(b, x as usize))
    };
    if let Some(x) = next(member_list(b, topo, i)?) {
        return Some(x);
    }
    let block = topo.blk[i] as usize;
    let owner = *topo.owner.get(block)?;
    if b.data[block][1] != u32_of(i) || owner == NONE || b.tags[owner as usize] != Tag::RefDyn {
        return None;
    }
    next(member_list(b, topo, owner as usize)?)
}

/// The statements after `i` in its block.
fn member_list<'a>(b: &'a Body, topo: &Topology, i: usize) -> Option<&'a [u32]> {
    let block = topo.blk[i];
    (block != NONE).then(|| &b.record(b.data[block as usize][0])[topo.pos[i] as usize + 1..])
}

/// Whether statement `x`'s place is all of value `v`.
fn whole_value(b: &Body, x: u32, v: u32) -> bool {
    let p = b.view(b.data[x as usize][0]);
    p.whole() && p.root == Root::Value(v)
}

/// The `ProviderAsRef` coercion that makes `ProviderGet` `i` a `&dyn`, a
/// local reference: the checker emits it right after the lookup
/// (`hd_check`'s `provider_get`), and a few statements at most come between.
/// `plain` says whether a type is a local reference.
pub fn provider_view(b: &Body, i: usize, plain: impl Fn(Ty) -> bool) -> Option<usize> {
    (i + 1..b.len().min(i + 5))
        .find(|&c| b.provider_ref(c) && b.data[c][0] == u32_of(i) && plain(b.ty[c]))
}
