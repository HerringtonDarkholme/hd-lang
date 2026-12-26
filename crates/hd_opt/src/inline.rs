//! What the driver answers the hd inliner (`selfhost/src/inline`) with, in
//! the terms both sides share: a declaration's inlining choice, the bound on
//! what one copy may add, and the callees-first order a release build owns
//! bodies in ([`bottom_up`]).

use hd_base::{DefId, Hash128, HashMap};
use hd_tir::ir::Body;

/// The most any site allows a copy to cost, in Wasm instructions: LLVM's
/// `-locally-hot-callsite-threshold` 525 (`InlineCost.cpp`) at 5 units an
/// IR instruction, each two Wasm instructions
/// (`selfhost/src/inline/policy.hd`).
pub const LOCALLY_HOT_THRESHOLD: usize = 525 * 2 / 5;

/// What one copy may add to its caller's metadata (records, locals,
/// constants and strings), whatever its price, so that many literal
/// rows cannot multiply by sites.
pub const COPY_METADATA_BUDGET: usize = 1024;

/// A declaration's inlining choice, decoded by the driver.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InlineHint {
    /// No decorator: use the compiler's ordinary profile-dependent rule.
    #[default]
    Default,
    /// Prefer a copy in every build, up to the hint threshold.
    Auto,
    /// Automatic binding of several shared inputs on local-reader targets.
    Shared,
    /// The only direct call of a private loop, in the named caller.
    Single(DefId),
    /// Require a copy at every statically known call.
    Always,
    /// Keep every call as a call.
    Never,
}

/// Group the lazy body keys once. Decode a module for this query only
/// if one of its functions is a candidate.
#[derive(Default)]
pub struct ModuleUses {
    pub bodies: Vec<Hash128>,
    pub callers: std::sync::OnceLock<HashMap<Hash128, DefId>>,
}

/// What preparing one copy read.
pub type CopyReads = Option<std::sync::Arc<[u8]>>;

/// Existing copy-metadata budget, exposed for generated traversal hook copies.
/// Vector lengths reject overbudget bodies before reading their elements.
#[must_use]
pub fn bounded_inline_metadata(body: &Body) -> Option<usize> {
    let mut remaining = COPY_METADATA_BUDGET;
    for len in [
        body.len(),
        body.extra.len(),
        body.local_ty.len(),
        body.consts.len(),
        body.sub_root.len(),
        body.cap_local.len(),
        body.label_inst.len(),
        body.fallback.len(),
        body.held_args.len(),
        body.loan_slots.len().saturating_mul(4),
        body.inlined.frames.len(),
        body.inlined.origins.len(),
        body.inlined.shared.len(),
        body.inlined.captures.len().saturating_mul(3),
        body.inlined.borrowed.len().saturating_mul(2),
    ] {
        let next = remaining.checked_sub(len)?;
        remaining = next;
    }
    for row in &body.loan_slots {
        remaining = remaining.checked_sub(row.path.len())?;
    }
    for text in &body.strings {
        let next = remaining.checked_sub(text.len().div_ceil(4).max(1))?;
        remaining = next;
    }
    Some(COPY_METADATA_BUDGET - remaining)
}

/// Visits the call graph from `roots` bottom-up with an iterative Tarjan
/// walk, so a deep call chain cannot overflow the stack: `scc` gets each
/// strongly connected component once every component its members call
/// has had its turn, with whether it is recursive (two members, or one
/// that calls itself). `done` marks the nodes an earlier walk finished,
/// which this one skips; `callees` gives a node's edges, once per node.
pub fn bottom_up<N: Copy + Eq + std::hash::Hash>(
    roots: &[N],
    done: &dyn Fn(N) -> bool,
    callees: &mut dyn FnMut(N) -> Vec<N>,
    scc: &mut dyn FnMut(&mut Vec<N>, bool),
) {
    let mut walk = hd_base::scc::Online::default();
    for &root in roots {
        walk.visit(root, |event| {
            match event {
                hd_base::scc::Event::Enter(n, out) => {
                    if done(n) {
                        return false;
                    }
                    out.extend(callees(n));
                }
                hd_base::scc::Event::Component(members, recursive) => {
                    scc(&mut members.to_vec(), recursive);
                }
                hd_base::scc::Event::Edge(_, _) | hd_base::scc::Event::Finish(_) => {}
            }
            true
        });
    }
}
