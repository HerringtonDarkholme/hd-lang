//! The copies that a run's instances of the optimizer's stage prepared for
//! inlining, and what making each read. The instances share no memory, so
//! each tells the driver what it made and asks before it makes one
//! (`selfhost/src/program/copies.hd`): a build makes a copy once and not once
//! for each worker.
//!
//! What a copy is does not depend on which instance made it, so two that make
//! one at the same moment tell the same, and the first is given.
//!
//! Which calls stay in functions that call each other in a cycle depends on
//! all of them. An instance that was given one of them and made the others
//! would not see the cycle, so it is given all or none, and which cycle each
//! is on.

use std::sync::Mutex;

use crate::tir::{Body, NONE};
use hd_base::append::AppendVec;
use hd_base::wire::Reader;
use hd_base::{Hash128, HashMap};
use hd_types::wire::Tables;

use super::opt_stage::Message;
use super::own::Node;
use super::own::reads::Reads;
use super::{Env, lock};

/// What a call of an instance copies, as the stage says it
/// (`pkg.program.copies`): that there is no answer, that the call stays, a
/// copy for any call, or one for a call whose constants are known.
const NO_ANSWER: u8 = 0;
const KEPT: u8 = 1;
const READY: u8 = 2;
const READER: u8 = 3;

struct Copy {
    node: Node,
    kind: u8,
    /// The parameters that a [`READER`] only reads through.
    refs: u64,
    body: Option<(Body, Hash128)>,
    /// What making it read, with a row for each other copy that it took
    /// ([`Reads::take`]).
    reads: Box<[u8]>,
}

/// Where the copy that all are given is, and the cycle it is on: the place of
/// the one that was told last of that, or [`NONE`].
#[derive(Clone, Copy)]
struct Given {
    place: u32,
    cycle: u32,
}

/// The copies of one run, by place.
pub(crate) struct Copies {
    /// Whether the run has several threads, and so an instance for each.
    pub(super) shared: bool,
    told: AppendVec<Copy>,
    made: Mutex<HashMap<Node, Given>>,
}

impl Copies {
    /// Those of a run on `threads` threads.
    pub(crate) fn new(threads: usize) -> Self {
        Copies {
            shared: threads > 1,
            told: AppendVec::new(),
            made: Mutex::default(),
        }
    }

    /// The reads of a job or of an answer of its, `rows`, with those of the
    /// copies that it took.
    pub(crate) fn reads(&self, rows: &[u8]) -> Reads {
        Reads::whole(rows, |place| Some(&*self.told.get(place)?.reads))
    }
}

impl Env<'_> {
    /// What a call of an instance copies, where an instance of the stage
    /// said. Cost: a lookup, and the wire form of the body.
    pub(super) fn copy_answer(
        &self,
        r: &mut Reader<'_>,
        t: &Tables,
        w: &mut Message<'_>,
    ) -> Option<()> {
        let node = (t.def(r.u32())?, t.list(r.u32())?);
        let copies = &self.p.copies;
        let given = lock(&copies.made).get(&node).copied();
        let Some(Given { place, cycle }) = given else {
            w.u8(NO_ANSWER);
            return Some(());
        };
        let copy = copies.told.get(place)?;
        if !copy.reads.is_empty() {
            w.reads.take(place);
        }
        w.u8(copy.kind);
        w.u32(cycle);
        if copy.kind == READER {
            w.u64(copy.refs);
        }
        if let Some((body, hash)) = &copy.body {
            w.hash(*hash);
            w.body(self.run, body);
        }
        Some(())
    }

    /// Keeps a copy that an instance of the stage made, and answers with
    /// what stands for its reads and its place. It says the places of the
    /// others on its cycle where that is known whole, and then all are given
    /// from here on, but for a cycle with a body that has no wire form.
    /// Cost: one read of the body's wire form, and a step for each of those.
    pub(super) fn copied_answer(
        &self,
        r: &mut Reader<'_>,
        t: &Tables,
        w: &mut Message<'_>,
    ) -> Option<()> {
        let node = (t.def(r.u32())?, t.list(r.u32())?);
        let reads: Box<[u8]> = r.blob().into();
        let whole = match r.u8() {
            0 => None,
            _ => Some((0..r.count()).map(|_| r.u32()).collect::<Vec<_>>()),
        };
        let kind = r.u8();
        let refs = if kind == READER { r.u64() } else { 0 };
        let body = match kind {
            NO_ANSWER => {
                r.hash();
                None
            }
            KEPT => None,
            READY | READER => {
                let hash = r.hash();
                Some((self.run.told_body(node.0, r, w.told)?, hash))
            }
            _ => return None,
        };
        if !r.ok() {
            return None;
        }
        let read = !reads.is_empty();
        let copies = &self.p.copies;
        let place = copies.told.push(Copy {
            node,
            kind,
            refs,
            body,
            reads,
        });
        if let Some(mut whole) = whole {
            let cycle = if whole.is_empty() { NONE } else { place };
            whole.push(place);
            let all = whole.iter().map(|place| copies.told.get(*place));
            let all = all.collect::<Option<Vec<_>>>()?;
            if all.iter().all(|copy| copy.kind != NO_ANSWER) {
                let mut made = lock(&copies.made);
                for (copy, place) in all.iter().zip(whole) {
                    made.entry(copy.node).or_insert(Given { place, cycle });
                }
            }
        }
        if read {
            w.reads.take(place);
        }
        w.u32(place);
        Some(())
    }

    /// The first of the instances asked about that is on a cycle of calls
    /// whose copies are given, or [`NONE`]. Cost: a lookup for each.
    pub(super) fn cycle_answer(
        &self,
        r: &mut Reader<'_>,
        t: &Tables,
        w: &mut Message<'_>,
    ) -> Option<()> {
        let cycle = r.u32();
        let nodes = (0..r.count()).map(|_| Some((t.def(r.u32())?, t.list(r.u32())?)));
        let nodes = nodes.collect::<Option<Vec<_>>>()?;
        if !r.ok() {
            return None;
        }
        let made = lock(&self.p.copies.made);
        let on = |node| made.get(node).is_some_and(|given| given.cycle == cycle);
        let first = nodes.iter().position(on).map(u32::try_from);
        w.u32(first.and_then(Result::ok).unwrap_or(NONE));
        Some(())
    }
}
