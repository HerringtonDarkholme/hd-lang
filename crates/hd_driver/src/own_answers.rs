//! The driver's answers to the ownership passes in the optimizer's stage
//! ([`crate::opt_stage`]), and that job itself
//! (`selfhost/src/program/owning.hd` asks, and `job.hd` runs it).
//!
//! What a type is, the stage works out of its declarations. A callee's
//! answer reads its summary, which is final once its component is owned.
//! What the members of the job's own component decide of each other, the
//! stage works out as well (`pkg.program.component`).

use std::sync::Arc;

use hd_base::wire::{Reader, Writer};
use hd_base::{NotImplemented, Stage, StageResult};
use hd_mono::ProgramEnv as _;
use hd_tir::ir::{Body, NONE};
use hd_tir::own::{OwnCx, ParamFields, Summary, Tri, Uncopied};
use hd_types::wire::Told;
use hd_types::{Ty, TyList};

use super::Env;
use super::opt_answers::{opt, unhex};
use super::opt_stage::{self, Made, Message, Note, Notes};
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
    pub(super) summary: Option<Summary>,
    pub(super) fields: ParamFields,
    /// The value parameters its callers pass with no count.
    pub(super) lends: u64,
    /// The reference parameters that its exclusive copy relies on, and the
    /// copy, where it has one.
    pub(super) exclusive: Option<(u64, Body)>,
}

/// What a job's result says of one body, before the driver checks it.
struct Owned {
    decided: Decided,
    uncopied: Vec<Uncopied>,
    lowered: Result<(), Unlowered>,
}

/// Why an owned body did not lower: the instruction or the vector type at
/// fault.
struct Unlowered {
    what: String,
    at: Option<u32>,
    ty: Option<Ty>,
}

pub(super) fn tri(t: Tri) -> u8 {
    match t {
        Tri::No => 0,
        Tri::Yes => 1,
        Tri::Maybe => 2,
    }
}

/// Whether there are `rows`, then their count and each.
fn rows(rows: Option<&[u32]>, w: &mut Writer) {
    if let Some(rows) = opt(rows, w) {
        w.len_of(rows);
        for &row in rows {
            w.u32(row);
        }
    }
}

impl Env<'_> {
    /// The ownership passes over the bodies `members` of one component,
    /// `recursive` when they call each other or one calls itself: the
    /// proofs, the conditional moves, the exits as statements, the vectors'
    /// legal forms and the tail calls are part of them. Gives each one's
    /// result, or why the passes refused it.
    ///
    /// # Errors
    /// The stage failed, or its result does not read.
    pub(super) fn own_in_stage(
        &self,
        members: &[Member],
        recursive: bool,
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
        let read = |r: &mut Reader<'_>, told: &mut Told| {
            let owned = members.iter().map(|_| self.read_owned(r, told));
            owned.collect::<Option<Vec<_>>>()
        };
        let made = match self.staged(&first.body, write, read)? {
            Made::Done(made) => made,
            Made::Refused(why) => return Err(NotImplemented::bug(Stage::Collect, why)),
        };
        let checked = members.iter().zip(made).map(|(m, made)| {
            let owned = made.map_err(|why| NotImplemented::bug(Stage::Collect, why))?;
            self.held(&m.body, owned)
        });
        Ok(checked.collect())
    }

    /// `owned`, which the stage made of `body`, once it holds as a body.
    fn held(&self, body: &Body, owned: Owned) -> StageResult<Decided> {
        let Owned {
            mut decided,
            uncopied,
            lowered,
        } = owned;
        let check = |made| {
            self.checked_made(body, made)
                .map_err(|why| self.failed(body, &why))
        };
        decided.body = check(decided.body)?;
        if !uncopied.is_empty() {
            self.uncopied(&decided.body, &uncopied)?;
        }
        if let Err(why) = lowered {
            return Err(self.unlowered(&decided.body, why));
        }
        decided.exclusive = match decided.exclusive {
            Some((relies, copy)) => Some((relies, check(copy)?)),
            None => None,
        };
        Ok(decided)
    }

    /// Holds `body`, in the form the store keeps, to the owned verifier:
    /// its first finding.
    pub(super) fn verify_elaborated(&self, body: &Body) -> StageResult<Option<String>> {
        let settled = Settling {
            marking: Marking::Template,
            lent: false,
            silent: false,
        };
        let job = self.own_job(opt_stage::VERIFY, body, settled);
        Ok(match self.staged(body, job, |_, _| Some(()))? {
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
            lent: false,
            silent: false,
        };
        let job = self.own_job(opt_stage::PRICE, body, settled);
        Ok(match self.staged(body, job, |r, _| Some(r.u64()))? {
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
            lent: false,
            silent: false,
        };
        let calls = (body.tags.iter()).filter(|&&tag| tag == hd_tir::Tag::Call);
        let n = calls.count();
        let job = self.own_job(opt_stage::CALLS, body, settled);
        let read = |r: &mut Reader<'_>, told: &mut Told| {
            let tables = self.read_told(r, told)?;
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
    fn read_unlowered(&self, r: &mut Reader<'_>, told: &mut Told) -> Option<Result<(), Unlowered>> {
        let what = r.str().to_owned();
        let at = Some(r.u32()).filter(|&at| at != NONE);
        let tables = self.read_told(r, told)?;
        let ty = match r.u32() {
            NONE => None,
            row => Some(tables.ty(row)?),
        };
        Some(if what.is_empty() {
            Ok(())
        } else {
            Err(Unlowered { what, at, ty })
        })
    }

    /// The error of a vector the target has no form for, which only an
    /// instance's types show: the program's, or the compiler's own.
    fn unlowered(&self, body: &Body, why: Unlowered) -> NotImplemented {
        let lanes = |ty| hd_mono::held::lane_count_error(&self.run.pool, self, ty);
        if let Some(e) = why.ty.and_then(lanes) {
            return e;
        }
        let Some(at) = why.at else {
            return NotImplemented::bug(Stage::Emit, why.what);
        };
        let e = NotImplemented::limit(Stage::Emit, hd_base::Limit::BitcastSize, why.what);
        let at = hd_tir::ir::SourceAt::of(body.item, body, at as usize);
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
            OwnCx::summarizes(self),
            self.checked_item(item),
            self.entry_root(item),
        ] {
            w.u8(u8::from(on));
        }
        w.u8(settling.marking as u8);
        w.u8(u8::from(settling.lent));
        w.u8(u8::from(settling.silent));
    }

    /// What the job made of one body, or why a pass refused it.
    fn read_owned(&self, r: &mut Reader<'_>, told: &mut Told) -> Option<Result<Owned, String>> {
        if r.u8() != 1 {
            return Some(Err(r.str().to_owned()));
        }
        let (pool, paths, syms) = self.tables();
        let mut decided = Decided {
            body: hd_tir::wire::read_told_body(r, pool, paths, syms, told)?,
            summary: None,
            fields: ParamFields::default(),
            lends: 0,
            exclusive: None,
        };
        decided.fields = (0..r.count())
            .map(|_| {
                let at = r.u32();
                let fields = (r.u8() != 0).then(|| (0..r.count()).map(|_| r.u32()).collect());
                (at, fields)
            })
            .collect();
        decided.summary = if r.u8() != 0 {
            Some(Summary {
                kept: r.u64(),
                borrows: r.u64(),
                returns: u8::try_from(r.u32()).ok(),
                writes: true,
            })
        } else {
            None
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
        let lowered = self.read_unlowered(r, told)?;
        decided.lends = r.u64();
        if r.u8() != 0 {
            let relies = r.u64();
            let copy = hd_tir::wire::read_told_body(r, pool, paths, syms, told)?;
            decided.exclusive = Some((relies, copy));
        }
        Some(Ok(Owned {
            decided,
            uncopied,
            lowered,
        }))
    }

    /// What the summary of instance `node` says of a call that runs it: all
    /// of it once the instance is owned; before, what holds for one job.
    fn summary_words(&self, node: Node, w: &mut Writer) {
        let settled = self.settled(node);
        w.u8(u8::from(settled));
        if let Some(at) = opt(self.return_loan_layout(node.0, node.1), w) {
            w.u8(at);
        }
        w.u64(self.lent_mask(node));
        if let Some(writes) = opt(self.recorded_writes(node), w) {
            super::own::walk::put_writes(w, writes);
        }
        let fields = self.param_fields(node);
        w.len_of(&fields);
        for (k, fields) in &fields {
            w.u32(*k);
            rows(fields.as_deref(), w);
        }
        if settled {
            let (lends, relies) = self.summary_masks(node);
            w.u64(lends);
            w.u64(relies);
        }
    }

    /// The answer to a question about the summaries of several callees, a
    /// count and their rows: each after the number of a note of its own, so
    /// a job that reads one depends on no other. An unsettled one holds for
    /// its job alone, whose own frame took its reads in: it needs no note.
    pub(super) fn summaries_answer(
        &self,
        words: &str,
        which: Notes,
        notes: &mut Vec<Arc<Note>>,
        told: &mut Told,
    ) -> Option<Vec<u8>> {
        let bytes = unhex(words)?;
        let r = &mut Reader::new(&bytes);
        let t = self.read_told(r, told)?;
        let mut w = Writer::default();
        for _ in 0..r.count() {
            let node = self.node(t.def(r.u32())?, t.list(r.u32())?);
            let answer = self.noted(notes, || {
                let mut w = Writer::default();
                self.owning(|| self.summary_words(node, &mut w));
                let settled = w.bytes.first() == Some(&1);
                (w.bytes, settled || which == Notes::All)
            });
            w.bytes.extend(answer);
        }
        r.ok().then_some(w.bytes)
    }
}
