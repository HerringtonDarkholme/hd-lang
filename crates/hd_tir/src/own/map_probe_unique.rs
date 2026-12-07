//! A map probe can need an unshared table before lending its value.
//! State each operation's action at its existing emission point: inserting
//! probes retain their short-loan conditions; mutable lookups make their
//! table unique before hashing and probing.

use super::OwnCx;
use crate::ir::{
    Body, Tag,
    count::{At, Info, Part},
    u32_of,
};

pub(super) fn counts(b: &Body, cx: &dyn OwnCx, i: usize, out: &mut Vec<(Tag, u32, Info)>) {
    if b.tags[i] == Tag::Call
        && b.callee(i).is_some_and(|callee| cx.is_map_probe(&callee))
        && matches!(b.call_args(i).len(), 2 | 3)
    {
        let info = Info::new(At::Operation, Part::Operand(0), 5);
        out.push((Tag::MakeUnique, u32_of(i), info));
    }
}
