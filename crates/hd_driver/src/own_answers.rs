//! The driver's answers to the ownership passes in the optimizer's stage
//! ([`crate::opt_stage`]), and that job itself
//! (`selfhost/src/program/owning.hd` asks, and `job.hd` runs it).
//!
//! What a type is, the stage works out of its declarations. A callee's
//! answer reads summaries, which its own component makes as it goes, so
//! the stage asks anew in each job, and these answers have no note: what
//! they read is recorded for the job's body as they are made.

use hd_base::wire::{Reader, Writer};
use hd_base::{NotImplemented, Stage, StageResult};
use hd_mono::ProgramEnv as _;
use hd_tir::ir::{Body, Callee, NONE};
use hd_tir::own::{OwnCx, ParamFields, Pass, Summary, Tri, Uncopied};
use hd_types::Ty;
use hd_types::wire::{Tables, Told};

use super::Env;
use super::opt_answers::{flags, opt, read_callee};
use super::opt_stage::{self, Made, Message};
use super::own::{Marking, Settling};

/// The body the stage's passes made, and what they tell of it.
pub(super) struct Decided {
    pub(super) summary: Option<Summary>,
    pub(super) relies: u64,
    pub(super) fields: ParamFields,
    pub(super) uncopied: Vec<Uncopied>,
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

fn arg(k: u32) -> usize {
    k as usize
}

impl Env<'_> {
    /// The ownership passes over `body`: the proofs, the conditional moves,
    /// the exits as statements, the vectors' legal forms and the tail calls
    /// are part of them.
    ///
    /// # Errors
    /// [`Env::clean`]'s, and a result that does not read.
    pub(super) fn own_in_stage(
        &self,
        body: &mut Body,
        settling: Settling,
        summarize: bool,
    ) -> StageResult<Decided> {
        let job = self.own_job(opt_stage::OWN, body, settling);
        let (_, (decided, lowered)) = self.stage(body, job, |r, told| {
            Some((
                self.read_decided(r, told, summarize)?,
                self.read_unlowered(r, told)?,
            ))
        })?;
        match lowered {
            Ok(()) => Ok(decided),
            Err(why) => Err(self.unlowered(body, why)),
        }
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

    /// What each call of `body` does, in order: whether it may write by its
    /// declaration, as the ownership passes read it, as the inliner does, and
    /// may go.
    #[cfg(feature = "testing")]
    pub(super) fn call_effects(&self, body: &Body) -> StageResult<Vec<[bool; 4]>> {
        let settled = Settling {
            marking: Marking::Template,
            lent: false,
            silent: false,
        };
        let calls = (body.tags.iter()).filter(|&&tag| tag == hd_tir::Tag::Call);
        let n = calls.count();
        let job = self.own_job(opt_stage::CALLS, body, settled);
        let read = |r: &mut Reader<'_>, _: &mut Told| {
            Some(
                (0..n)
                    .map(|_| std::array::from_fn(|_| r.u8() != 0))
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
        let shape = |ty| hd_layout::vector_shape(&self.run.pool, self, ty);
        if let Some(Err(e)) = why.ty.and_then(shape) {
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

    /// The kept bits of `body` by the ownership passes alone, whose output
    /// is dropped; `None` when they refuse it or it has no summary. A stage
    /// that fails here fails again, and is reported, when the body is owned.
    pub(super) fn trial_kept(&self, body: &Body, settling: Settling) -> Option<u64> {
        let job = self.own_job(opt_stage::KEPT, body, settling);
        let made = self.staged(body, job, |r, told| self.read_decided(r, told, true));
        match made.ok()? {
            Made::Done(decided) => decided.summary.map(|s| s.kept),
            Made::Refused(_) => None,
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
            self.rechecking(),
        ] {
            w.u8(u8::from(on));
        }
        w.u8(settling.marking as u8);
        w.u8(u8::from(settling.lent));
        w.u8(u8::from(settling.silent));
    }

    fn read_decided(
        &self,
        r: &mut Reader<'_>,
        told: &mut Told,
        summarize: bool,
    ) -> Option<Decided> {
        let relies = r.u64();
        let fields = (0..r.count())
            .map(|_| {
                let at = r.u32();
                let known = r.u8() != 0;
                (at, known.then(|| (0..r.count()).map(|_| r.u32()).collect()))
            })
            .collect();
        let kept = (r.u8() != 0).then(|| (r.u64(), r.u64(), u8::try_from(r.u32()).ok()));
        let tables = self.read_told(r, told)?;
        let uncopied = (0..r.count())
            .map(|_| {
                Some(Uncopied {
                    inst: r.u32(),
                    capture: Some(r.u32()).filter(|&c| c != NONE),
                    retain: r.u8() != 0,
                    copies: if r.u8() != 0 { Tri::No } else { Tri::Maybe },
                    ty: tables.ty(r.u32())?,
                })
            })
            .collect::<Option<_>>()?;
        Some(Decided {
            summary: kept
                .filter(|_| summarize)
                .map(|(kept, borrows, returns)| Summary {
                    kept,
                    borrows,
                    returns,
                    writes: true,
                }),
            relies,
            fields,
            uncopied,
        })
    }

    /// The answers about a callee, which hold for one job.
    pub(super) fn own_call_answer(
        &self,
        kind: &str,
        r: &mut Reader<'_>,
        t: &Tables,
        w: &mut Message<'_>,
    ) -> Option<()> {
        match kind {
            "own_call" => {
                let callee = &read_callee(r, t)?;
                let settled = self.settled(callee);
                w.u8(u8::from(settled));
                w.u32(flags(&[
                    self.call_has_requirement_context(callee),
                    self.retains_result(callee),
                    self.call_reads_storage_only(callee),
                    self.wrapping_add(callee),
                    self.pointer_ref(callee),
                    self.plain_result(callee),
                ]));
                for at in [self.returned_loan(callee), self.shared_argument(callee)] {
                    if let Some(at) = opt(at, w) {
                        w.u8(at);
                    }
                }
                w.u32(OwnCx::raw_addresses(self, callee));
                if let Some(writes) = opt(self.recorded_writes(callee), w) {
                    super::own::walk::put_writes(w, writes);
                }
                // A first reading of an argument settles it for every later
                // caller ([`Env::summary_lends`]), so only a settled callee
                // gives the answers no pass has asked for yet.
                let n = if settled { self.call_arity(callee) } else { 0 };
                w.u32(hd_tir::ir::u32_of(n));
                for k in 0..n {
                    let on = (0..STORES).map(|which| self.argument(callee, which, k, n));
                    w.u32(flags(&on.collect::<Option<Vec<_>>>()?));
                    w.u64((0..n).fold(0, |mask, from| {
                        mask | u64::from(self.stores_arg(callee, k, from)) << from
                    }));
                }
            }
            "own_argument" => {
                let (which, k, n) = (r.u32(), arg(r.u32()), arg(r.u32()));
                let callee = &read_callee(r, t)?;
                w.u32(u32::from(self.argument(callee, which, k, n)?));
            }
            "own_fields" => {
                let k = arg(r.u32());
                let callee = &read_callee(r, t)?;
                w.u8(u8::from(self.settled(callee)));
                let mut fields = Vec::new();
                let known = self.param_fields(callee, k, &mut fields);
                rows(known.then_some(&fields), w);
            }
            "own_receiver" => {
                let receiver = t.ty(r.u32())?;
                let callee = read_callee(r, t)?;
                w.u8(u8::from(self.dynamic_receiver_may_load(&callee, receiver)));
            }
            _ => return None,
        }
        Some(())
    }

    /// Question `which` of argument `k` of `n` of `callee`.
    fn argument(&self, callee: &Callee, which: u32, k: usize, n: usize) -> Option<bool> {
        Some(match which {
            0 => self.pass(callee, k, n) == Pass::Lent,
            1 => self.cold_argument_transfers(callee, k, n),
            2 => self.call_argument_may_own(callee, k, n),
            3 => self.keeps(callee, k, n),
            STORES => self.stores_arg(callee, k, n),
            _ => return None,
        })
    }

    /// The arguments a call of `callee` passes, whose answers go in one
    /// message; 0 for more than its masks have bits, asked one by one.
    fn call_arity(&self, callee: &Callee) -> usize {
        let def = match *callee {
            Callee::Item { def, .. } => def,
            Callee::TraitMethod { method, .. } => method,
        };
        let n = self.sig(def).map_or(0, |sig| self.arity(def, sig));
        if n > 64 { 0 } else { n }
    }
}

/// The question of [`Env::argument`] whose second number is an argument too.
const STORES: u32 = 4;
