//! Raw Buffer rooms use the ordinary allocator in unchecked builds. In a
//! checked build their allocation and both free paths use the same ledger
//! as objects, before any room body can be copied into a caller.

use crate::tir::Body;
use hd_base::{DefId, Hash128, StableHasher};

use crate::Run;

/// The key of a body of hash `hash` that calls the function of path hash `to`
/// for another.
pub(super) fn key(hash: Hash128, to: Hash128) -> Hash128 {
    let mut digest = StableHasher::new("checked-room-calls-v1");
    digest.hash(hash);
    digest.hash(to);
    digest.finish()
}

impl Run<'_> {
    /// The function whose calls in `body` run another in a checked build, and
    /// that one.
    pub(super) fn checked_room_call(&self, body: &Body) -> Option<(DefId, DefId)> {
        if !self.checked() {
            return None;
        }
        let known = self.names().known;
        let (from, to) = if body.item == known.room {
            (known.alloc, known.checked_allocate)
        } else if body.item == known.free_room {
            (known.free_sized, known.checked_free_sized)
        } else if body.item == known.cycle_collect {
            (known.free_block, known.checked_free_acyclic)
        } else {
            return None;
        };
        body.names(from).then_some((from, to))
    }
}
