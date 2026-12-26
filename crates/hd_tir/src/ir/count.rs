//! One count statement shape, independent of the boundary that runs it.

use super::{Body, Tag};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u32)]
pub enum At {
    Value,
    Operation,
    Entry,
    Exit,
    Cold,
    CacheRead,
    CacheWrite,
    Materialize,
    FrameDrop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Part {
    Result,
    Local(u32),
    /// Provider data kept by an ABI row or a constructed context's row.
    Row,
    Operand(u32),
    Child,
    Waker,
    Referent(u32),
    /// Copied fields of a newly constructed closure environment.
    Captures,
    /// Owned ABI parameters copied from a call's flattened arguments.
    Arguments,
    /// Completed child results still held by a fixed-arity join point.
    Results,
    /// A dynamic receiver loaded from reference storage for one call.
    DynamicReceiver,
}

/// The record in a count action's second word. Its first word names
/// the instruction whose value, operation or function boundary it counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Info {
    pub at: At,
    pub part: Part,
    pub reason: u32,
}

impl Info {
    #[must_use]
    pub fn read(b: &Body, i: usize) -> Option<Self> {
        if !matches!(b.tags.get(i), Some(Tag::Retain | Tag::Release)) {
            return None;
        }
        let [at, part, index, reason] = *b.record(b.data[i][1]) else {
            return None;
        };
        let at = match at {
            0 => At::Value,
            1 => At::Operation,
            2 => At::Entry,
            3 => At::Exit,
            4 => At::Cold,
            5 => At::CacheRead,
            6 => At::CacheWrite,
            7 => At::Materialize,
            8 => At::FrameDrop,
            _ => return None,
        };
        let part = match (part, index) {
            (0, 0) => Part::Result,
            (1, l) if (l as usize) < b.local_ty.len() => Part::Local(l),
            (2, 0) => Part::Row,
            (3, n) => Part::Operand(n),
            (4, 0) => Part::Child,
            (5, 0) => Part::Waker,
            (6, l) if (l as usize) < b.local_ty.len() => Part::Referent(l),
            (7, 0) => Part::Captures,
            (8, 0) => Part::Arguments,
            (9, 0) => Part::Results,
            (10, 0) => Part::DynamicReceiver,
            _ => return None,
        };
        (reason < 9).then_some(Self { at, part, reason })
    }
}
