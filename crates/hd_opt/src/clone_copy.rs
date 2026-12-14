//! The builtin `clone` of a `Copy` type as the copy it is
//! (`ref.clone.copy`), on TIR, before the ownership passes. A type with
//! no `Clone` implementation of its own clones by copying; the solver
//! answers its `Clone` with the builtin candidate, and a call chosen
//! that way would run `std.core.copy_clone`, a function whose body is
//! `*value`. Here the call becomes that read: `Call clone (%r)` over a
//! shared `%r = Ref P` reads `P`, and over any other reference value reads
//! `[*%r]`. The ownership passes then give the read the count a copy
//! takes, as they give `let x = y`, so `y.clone()` emits what `y` does.
//!
//! The reference is rustc's builtin `Clone` shim for `Copy` types
//! (`build_clone_shim`, `CloneShimBuilder::copy_shim`), a body of one
//! `*self` copy that the MIR inliner always takes, so codegen never sees
//! a call.
//!
//! The `Ref` the receiver took is left for [`crate::dead`], which drops
//! a loan whose reference nothing else uses; the caller runs it when
//! this pass changed the body.
//!
//! cost: one pass over the instructions, decoding the callee of each
//! `Call`; one place record for each rewritten call over a reference
//! value. O(instructions + rewritten calls).

use hd_base::DefId;
use hd_tir::ir::{Body, Callee, ChoiceKind, ReadMode, Tag, place, ref_word};

/// Rewrites each call of `clone`, the `Clone` trait's method, chosen as
/// the builtin candidate, into a read of its receiver's referent.
/// Returns whether any call changed.
pub fn run(b: &mut Body, clone: DefId) -> bool {
    if clone == DefId::NONE {
        return false;
    }
    let mut read = Vec::new();
    for i in 0..b.len() {
        if b.tags[i] != Tag::Call {
            continue;
        }
        let Some(Callee::TraitMethod {
            trait_,
            choice: (ChoiceKind::Builtin, selected),
            ..
        }) = b.callee(i)
        else {
            continue;
        };
        let &[receiver] = b.call_args(i) else {
            continue;
        };
        if trait_ != clone || selected != 1 + hd_types::solver::BuiltinImpl::Clone as u32 {
            continue;
        }
        // A shared `Ref` of a place, through coercions that keep its
        // value: the clone reads that place. A `&mut` one stays a read
        // through the reference, so its loan is the one in force.
        let at = match b.direct_value(receiver) {
            Some(r) if b.tags[r] == Tag::Ref && b.data[r][1] & ref_word::MUT == 0 => b.data[r][0],
            _ => b.push_record(&[place::ROOT_VALUE, receiver, place::PROJ_DEREF]),
        };
        b.tags[i] = Tag::Read;
        b.data[i] = [at, ReadMode::Copy as u32];
        read.push(hd_tir::ir::u32_of(i));
    }
    // A clone that became a read is a call no more: its call-loan rows
    // go with it (invariant 16). `read` is in instruction order.
    b.loan_slots
        .retain(|r| read.binary_search(&r.call).is_err());
    !read.is_empty()
}
