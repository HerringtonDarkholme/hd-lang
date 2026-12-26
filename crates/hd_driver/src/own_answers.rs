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
use hd_tir::own::{Tri, Uncopied};
use hd_tir::{Body, NONE};
use hd_types::TyList;
use hd_types::wire::Told;

use super::Env;
use super::opt_answers::unhex;
use super::opt_stage::{self, Made, Message};
use super::own::reads::Reads;
use super::own::recorded::Summary;
use super::own::{Marking, Node, Settling};

/// A body for the ownership passes: instance `(body.item, args)`.
pub(super) struct Member {
    pub(super) body: Body,
    pub(super) args: TyList,
    pub(super) settling: Settling,
    /// Whether callers read what the passes tell of it: no call names a body
    /// that collection makes.
    pub(super) told: bool,
}

/// The body the stage's passes made, and what they tell of it.
pub(super) struct Decided {
    pub(super) body: Body,
    pub(super) summary: Summary,
    /// Its exclusive copy, where the summary relies on parameters.
    pub(super) exclusive: Option<Body>,
}

/// What a job's result says of one body, before the driver checks it.
struct Owned {
    decided: Decided,
    uncopied: Vec<Uncopied>,
    lowered: Result<(), Unlowered>,
}

/// Why an owned body did not lower: a vector type that has a lane count none
/// may have, or the instruction at fault.
struct Unlowered {
    what: String,
    lanes: bool,
    at: Option<u32>,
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
                self.own_words(m.body.item, m.settling, w);
                w.u8(u8::from(m.told));
                w.u8(u8::from(self.called_by_glue(m.body.item)));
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
        let checked = made.into_iter().map(|made| {
            let owned = made.map_err(|why| NotImplemented::bug(Stage::Collect, why))?;
            self.held(owned)
        });
        Ok(checked.collect())
    }

    /// What the stage made of a body, or why no instance has it.
    fn held(&self, owned: Owned) -> StageResult<Decided> {
        let Owned {
            decided,
            uncopied,
            lowered,
        } = owned;
        if !uncopied.is_empty() {
            self.uncopied(&decided.body, &uncopied)?;
        }
        if let Err(why) = lowered {
            return Err(self.unlowered(&decided.body, why));
        }
        Ok(decided)
    }

    /// Holds `body`, in the form the store keeps, to the owned verifier:
    /// its first finding.
    pub(super) fn verify_elaborated(&self, body: &Body) -> StageResult<Option<String>> {
        let settled = Settling {
            marking: Marking::Template,
            declared: false,
            silent: false,
        };
        let job = self.own_job(opt_stage::VERIFY, body, settled);
        Ok(match self.staged(body, job, |_, _, _| Some(()))? {
            Made::Done(()) => None,
            Made::Refused(why) => Some(why),
        })
    }

    /// What every row of `body` costs, as the inliner prices a copy's
    /// (`selfhost/src/program/cost.hd`).
    #[cfg(feature = "testing")]
    pub(super) fn price(&self, body: &Body) -> StageResult<Option<u64>> {
        let settled = Settling {
            marking: Marking::Template,
            declared: false,
            silent: false,
        };
        let job = self.own_job(opt_stage::PRICE, body, settled);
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
        let settled = Settling {
            marking: Marking::Template,
            declared: false,
            silent: false,
        };
        let job = self.own_job(opt_stage::CALLS, body, settled);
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

    /// Whether the body lowered.
    fn read_unlowered(r: &mut Reader<'_>) -> Result<(), Unlowered> {
        let lanes = r.u8() != 0;
        let what = r.str().to_owned();
        let at = Some(r.u32()).filter(|&at| at != NONE);
        if what.is_empty() {
            Ok(())
        } else {
            Err(Unlowered { what, lanes, at })
        }
    }

    /// The error of a vector the target has no form for, which only an
    /// instance's types show: the program's, or the compiler's own.
    fn unlowered(&self, body: &Body, why: Unlowered) -> NotImplemented {
        if why.lanes {
            return NotImplemented::limit(Stage::Emit, hd_base::Limit::LaneCount, why.what);
        }
        let Some(at) = why.at else {
            return NotImplemented::bug(Stage::Emit, why.what);
        };
        let e = NotImplemented::limit(Stage::Emit, hd_base::Limit::BitcastSize, why.what);
        let at = hd_tir::SourceAt::of(body.item, body, at as usize);
        match self.source_span(at) {
            Some(span) => e.at(span),
            None => e,
        }
    }

    fn own_job(
        &self,
        kind: u8,
        body: &Body,
        settling: Settling,
    ) -> impl FnOnce(&Body, &mut Message<'_>) -> Result<(), String> + use<'_> {
        let item = body.item;
        move |body, w| {
            w.u8(kind);
            self.own_words(item, settling, w);
            self.tell_body(body, w)
        }
    }

    /// What an ownership job says of a body of `item` before the body
    /// (`pkg.program.job.owned_job`).
    pub(super) fn own_words(&self, item: hd_base::DefId, settling: Settling, w: &mut Message<'_>) {
        for on in [
            self.run.summarizes(),
            self.checked_item(item),
            self.entry_root(item),
        ] {
            w.u8(u8::from(on));
        }
        w.u8(settling.marking as u8);
        w.u8(u8::from(settling.declared));
        w.u8(u8::from(settling.silent));
    }

    /// What the job made of one body, or why a pass refused it.
    fn read_owned(&self, r: &mut Reader<'_>, told: &mut Told) -> Option<Result<Owned, String>> {
        if r.u8() != 1 {
            return Some(Err(r.str().to_owned()));
        }
        let (pool, paths, syms) = self.tables();
        let body = Body::read_told(r, (pool, paths, syms), told)?;
        let mut summary = Summary {
            fields: r.blob().into(),
            view: r.blob().into(),
            lends: r.u64(),
            relies: 0,
        };
        let tables = self.read_told(r, told)?;
        let uncopied = (0..r.count()).map(|_| {
            Some(Uncopied {
                inst: r.u32(),
                capture: Some(r.u32()).filter(|&c| c != NONE),
                retain: r.u8() != 0,
                copies: if r.u8() != 0 { Tri::No } else { Tri::Maybe },
                ty: tables.ty(r.u32())?,
            })
        });
        let uncopied = uncopied.collect::<Option<Vec<_>>>()?;
        let lowered = Self::read_unlowered(r);
        summary.relies = r.u64();
        let exclusive = if summary.relies == 0 {
            None
        } else {
            Some(Body::read_told(r, (pool, paths, syms), told)?)
        };
        Some(Ok(Owned {
            decided: Decided {
                body,
                summary,
                exclusive,
            },
            uncopied,
            lowered,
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
            w.blob(&self.param_fields(node, reads));
            let (lends, relies) = self.summary_masks(node, reads);
            w.u64(lends);
            w.u64(relies);
        } else {
            w.blob(&[]);
        }
    }

    /// The answer to a question about the summaries of several callees, a
    /// count and their rows: each after what it read, so a job that reads one
    /// depends on no other.
    pub(super) fn summaries_answer(&self, words: &str, told: &mut Told) -> Option<Vec<u8>> {
        let bytes = unhex(words)?;
        let r = &mut Reader::new(&bytes);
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
