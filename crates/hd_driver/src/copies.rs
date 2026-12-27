//! The copies that a run's instances of the optimizer's stage prepared for
//! inlining, and what making each read. The instances share no memory, so
//! each tells the driver what it made and asks before it makes one
//! (`selfhost/src/program/copies.hd`): a build makes a copy once and not once
//! for each worker.
//!
//! What a copy is does not depend on which instance made it, so two that make
//! one at the same moment tell the same, and the first is given.

use std::sync::Mutex;

use hd_base::append::AppendVec;
use hd_base::wire::Reader;
use hd_base::{Hash128, HashMap};
use hd_tir::Body;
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
    kind: u8,
    /// The parameters that a [`READER`] only reads through.
    refs: u64,
    body: Option<(Body, Hash128)>,
    /// What making it read, with a row for each other copy that it took
    /// ([`Reads::take`]).
    reads: Box<[u8]>,
}

/// The copies of one run, by place.
pub(crate) struct Copies {
    /// Whether the run has several threads, and so an instance for each.
    pub(super) shared: bool,
    told: AppendVec<Copy>,
    /// The place of each instance's.
    made: Mutex<HashMap<Node, u32>>,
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
        let place = lock(&copies.made).get(&node).copied();
        let Some(place) = place else {
            w.u8(NO_ANSWER);
            return Some(());
        };
        let copy = copies.told.get(place)?;
        if !copy.reads.is_empty() {
            w.reads.take(place);
        }
        w.u8(copy.kind);
        if copy.kind == READER {
            w.u64(copy.refs);
        }
        if let Some((body, hash)) = &copy.body {
            w.hash(*hash);
            self.tell_body(body, w).ok()?;
        }
        Some(())
    }

    /// Keeps a copy that an instance of the stage made, and answers with
    /// what stands for its reads. One whose body has no wire form is not
    /// kept for others. Cost: one read of the body's wire form.
    pub(super) fn copied_answer(
        &self,
        r: &mut Reader<'_>,
        t: &Tables,
        w: &mut Message<'_>,
    ) -> Option<()> {
        let node = (t.def(r.u32())?, t.list(r.u32())?);
        let reads: Box<[u8]> = r.blob().into();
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
                Some((w.read_body(r, self.tables())?, hash))
            }
            _ => return None,
        };
        let read = !reads.is_empty();
        let copies = &self.p.copies;
        let place = copies.told.push(Copy {
            kind,
            refs,
            body,
            reads,
        });
        if kind != NO_ANSWER {
            lock(&copies.made).entry(node).or_insert(place);
        }
        if read {
            w.reads.take(place);
        }
        w.u8(1);
        Some(())
    }
}
