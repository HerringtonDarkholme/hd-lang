//! A map probe can need an unshared table before lending its value.
//! State that operation's action without moving its check ahead of the
//! hash/probe or out of its hit/miss and short-loan conditions.

use super::OwnCx;
use crate::ir::{
    Body, Tag,
    count::{At, Info, Part},
    u32_of,
};

pub(super) fn counts(b: &Body, cx: &dyn OwnCx, i: usize, out: &mut Vec<(Tag, u32, Info)>) {
    if b.tags[i] == Tag::Call
        && b.callee(i).is_some_and(|callee| cx.is_map_probe(&callee))
        && b.call_args(i).len() == 3
    {
        let info = Info::new(At::Operation, Part::Operand(0), 5);
        out.push((Tag::MakeUnique, u32_of(i), info));
    }
}
