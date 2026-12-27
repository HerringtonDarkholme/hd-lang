//! The driver's answers to the ownership passes in the optimizer's stage
//! ([`crate::opt_stage`]), and that job itself
//! (`selfhost/src/program/owning.hd` asks, and `job.hd` runs it).
//!
//! What a type is, the stage works out of its declarations. A callee's
//! answer reads its summary, which is final once its component is owned.
//! What the members of the job's own component decide of each other, the
//! stage works out as well (`pkg.program.component`).

use hd_base::wire::{Reader, Writer};
use hd_base::{NotImplemented, Stage, StageResult};
use hd_tir::Body;
use hd_types::TyList;
use hd_types::wire::Told;

use super::Env;
use super::collect_stage::DONE;
use super::opt_stage::{self, Made, Message};
use super::own::Node;
use super::own::reads::{Kind, Reads};
use super::own::recorded::Summary;

/// A body for the ownership passes: instance `(body.item, args)`.
pub(super) struct Member {
    pub(super) body: Body,
    pub(super) args: TyList,
    /// Whether the walk before found that it writes nothing a caller reaches,
    /// which the passes must keep so.
    pub(super) silent: bool,
}

/// The body the stage's passes made, and what they tell of it.
pub(super) struct Decided {
    pub(super) body: Body,
    pub(super) summary: Summary,
    /// What the scans of `body`, and then those of `exclusive`, ask for
    /// (`pkg.mono.scans`), which only the stage reads: of each first without
    /// the syntax nodes, and then those. Empty where none is kept.
    pub(super) scans: Vec<u8>,
    /// Its exclusive copy, where the summary relies on parameters.
    pub(super) exclusive: Option<Body>,
}

impl Env<'_> {
    /// The ownership passes over the bodies `members` of one component,
    /// `recursive` when they call each other or one calls itself: the
    /// proofs, the conditional moves, the exits as statements, the vectors'
    /// legal forms and the tail calls are part of them. Gives each one's
    /// result, or why the passes refused it. `reads` takes in what they read.
    ///
    /// # Errors
    /// The stage failed, or its result does not read.
    pub(super) fn own_in_stage(
        &self,
        members: &[Member],
        recursive: bool,
        reads: &mut Reads,
    ) -> StageResult<Vec<StageResult<Decided>>> {
        let Some(first) = members.first() else {
            return Ok(Vec::new());
        };
        let write = |_: &Body, w: &mut Message<'_>| {
            w.u8(opt_stage::OWN);
            w.u8(u8::from(recursive));
            w.len_of(members);
            for m in members {
                w.u8(u8::from(self.entry_root(m.body.item)));
                w.u8(u8::from(m.silent));
                self.tell_body(&m.body, w)?;
                (self.write_list(m.args, w))
                    .ok_or_else(|| "its arguments have no wire form".to_owned())?;
            }
            Ok(())
        };
        let read = |r: &mut Reader<'_>, told: &mut Told, read| {
            reads.extend(&read);
            let owned = members.iter().map(|_| self.read_owned(r, told));
            owned.collect::<Option<Vec<_>>>()
        };
        let made = match self.staged(&first.body, write, read)? {
            Made::Done(made) => made,
            Made::Refused(why) => return Err(NotImplemented::bug(Stage::Collect, why)),
        };
        Ok(made)
    }

    /// Holds `body`, in the form the store keeps, to the owned verifier:
    /// its first finding.
    pub(super) fn verify_elaborated(&self, body: &Body) -> StageResult<Option<String>> {
        let job = |body: &Body, w: &mut Message<'_>| {
            w.u8(opt_stage::VERIFY);
            w.u8(u8::from(self.entry_root(body.item)));
            self.tell_body(body, w)
        };
        Ok(match self.staged(body, job, |_, _, _| Some(()))? {
            Made::Done(()) => None,
            Made::Refused(why) => Some(why),
        })
    }

    /// What every row of `body` costs, as the inliner prices a copy's
    /// (`selfhost/src/program/cost.hd`).
    #[cfg(feature = "testing")]
    pub(super) fn price(&self, body: &Body) -> StageResult<Option<u64>> {
        let job = |body: &Body, w: &mut Message<'_>| {
            w.u8(opt_stage::PRICE);
            self.tell_body(body, w)
        };
        Ok(match self.staged(body, job, |r, _, _| Some(r.u64()))? {
            Made::Done(price) => Some(price),
            Made::Refused(_) => None,
        })
    }

    /// What each call of `body` does, in order: the item it runs, or is
    /// declared by where none is chosen; and whether it may write by its
    /// declaration, as the ownership passes read it, as the inliner does, and
    /// may go.
    #[cfg(feature = "testing")]
    pub(super) fn call_effects(
        &self,
        body: &Body,
    ) -> StageResult<Vec<(hd_base::DefId, [bool; 4])>> {
        let job = |body: &Body, w: &mut Message<'_>| {
            w.u8(opt_stage::CALLS);
            self.tell_body(body, w)
        };
        let read = |r: &mut Reader<'_>, told: &mut Told, _| {
            let tables = self.read_told(r, told)?;
            let n = r.count();
            let items: Option<Vec<_>> = (0..n).map(|_| tables.def(r.u32())).collect();
            Some(
                (items?.into_iter())
                    .map(|item| (item, std::array::from_fn(|_| r.u8() != 0)))
                    .collect(),
            )
        };
        Ok(match self.staged(body, job, read)? {
            Made::Done(calls) => calls,
            Made::Refused(_) => Vec::new(),
        })
    }

    /// What the job made of one body, or why no instance has it.
    pub(super) fn read_owned(
        &self,
        r: &mut Reader<'_>,
        told: &mut Told,
    ) -> Option<StageResult<Decided>> {
        let status = r.u8();
        if status != DONE {
            return Some(Err(self.read_stop(status, r, told, &[])?.error));
        }
        let (pool, paths, syms) = self.tables();
        let body = Body::read_told(r, (pool, paths, syms), told)?;
        let summary = Summary::read(r);
        let exclusive = if summary.has_copy() {
            Some(Body::read_told(r, (pool, paths, syms), told)?)
        } else {
            None
        };
        let scans = r.blob().to_vec();
        Some(Ok(Decided {
            body,
            summary,
            scans,
            exclusive,
        }))
    }

    /// What the summary of instance `node` says of a call that runs it: all
    /// of it once the instance is owned; before, what holds for one job. A
    /// job asks before of its own component's members alone, whose own passes
    /// write the rest, so only what the walk found is a read.
    fn summary_words(&self, node: Node, w: &mut Writer, reads: &mut Reads) {
        let settled = self.settled(node);
        w.u8(u8::from(settled));
        // The construction of a suspension does not do what its poll does.
        if !self.run.summarizes() || self.suspends(node.0) {
            w.u8(0);
        } else {
            self.write_memory(node, w, reads);
        }
        if settled {
            for kind in [Kind::Exclusive, Kind::Fields, Kind::Lent] {
                w.blob(&self.told_of(node, kind, reads).unwrap_or_default());
            }
        }
    }

    /// The answer to a question about the summaries of several callees, a
    /// count and their rows: each after what it read, so a job that reads one
    /// depends on no other.
    pub(super) fn summaries_answer(&self, bytes: &[u8], told: &mut Told) -> Option<Vec<u8>> {
        let r = &mut Reader::new(bytes);
        let t = self.read_told(r, told)?;
        let mut w = Message::new(told);
        for _ in 0..r.count() {
            let node = self.node(t.def(r.u32())?, t.list(r.u32())?);
            let (mut words, mut reads) = (Writer::default(), Reads::default());
            self.summary_words(node, &mut words, &mut reads);
            w.blob(reads.rows());
            w.bytes.extend(words.bytes);
        }
        r.ok().then(|| w.stated())
    }
}
