//! What the calls of a finished body do with counts and memory, asked of the
//! optimizer's stage (`selfhost/src/program/sites.hd`): emission's lists
//! ([`BodyCalls`]), what a call of open code moves in ([`super::program`]),
//! and the function values a call keeps, which the `own` view shows.
//!
//! Cost: one pass over a body's rows, and one job for all the bodies asked
//! about together, or two where some refer to a pointer's target; a job names
//! each distinct callee once. None for bodies that call nothing.

use std::sync::Arc;

use hd_base::wire::Reader;
use hd_base::{DefId, HashMap, HashSet, StageResult};
use hd_tir::ir::{Body, Callee, Tag, u32_of};
use hd_types::Ty;
use hd_wasm::BodyCalls;

use super::super::Env;
use super::super::opt_answers::callee_words;
use super::super::opt_stage::Note;

/// What a job asks beside the arguments that move in.
const COUNTS: u8 = 1;
const KEEPS: u8 = 2;
/// What a job asks in place of all else: which sites are quiet.
const WRITES: u8 = 4;

/// What an answer says of its site.
const OPEN: u8 = 1;
const QUIET: u8 = 2;
const REFERS: u8 = 4;

/// What a call runs: a function value, by its type, or a callee, at once or
/// as a suspension.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Runs {
    Value(Ty),
    Callee(Callee, bool),
}

/// What one site does.
pub(in super::super) struct Does {
    /// No impl is chosen for its receiver.
    open: bool,
    /// It writes no memory that its caller can reach.
    quiet: bool,
    /// It refers to a pointer's target.
    refers: bool,
    /// The arguments whose counts move in.
    owned: Vec<u32>,
    /// Those of a function value's that stay with the caller all the same,
    /// or those a call keeps.
    kept: Vec<u32>,
    /// What answering it read.
    notes: Vec<Arc<Note>>,
}

/// The distinct sites of a job, in the order it asks about them.
#[derive(Default)]
struct Sites {
    places: HashMap<(Runs, u32), usize>,
    distinct: Vec<(Runs, u32)>,
}

impl Sites {
    /// Each call of `body` that `wanted` picks, with the place of its site.
    fn add(&mut self, body: &Body, wanted: impl Fn(&Runs) -> bool) -> Vec<(u32, usize)> {
        let mut calls = Vec::new();
        for (i, tag) in body.tags.iter().enumerate() {
            let runs = match tag {
                Tag::CallValue => Runs::Value(body.value_ty(body.data[i][0]).unwrap_or(Ty::POISON)),
                Tag::Call | Tag::Await => match body.callee(i) {
                    Some(callee) => Runs::Callee(callee, *tag == Tag::Call),
                    None => continue,
                },
                _ => continue,
            };
            if !wanted(&runs) {
                continue;
            }
            let at = self.place((runs, u32_of(body.call_args(i).len())));
            calls.push((u32_of(i), at));
        }
        calls
    }

    /// The place of `site`, which the job asks about too.
    fn place(&mut self, site: (Runs, u32)) -> usize {
        let distinct = &mut self.distinct;
        *self.places.entry(site).or_insert_with_key(|site| {
            distinct.push(site.clone());
            distinct.len() - 1
        })
    }
}

impl Does {
    /// The next answer in `r`, `None` when it names a note that is not among
    /// `notes`.
    fn read(r: &mut Reader<'_>, notes: &[Arc<Note>]) -> Option<Self> {
        let notes = (0..r.count())
            .map(|_| notes.get(r.u32() as usize).cloned())
            .collect::<Option<_>>()?;
        let flags = r.u8();
        let mut positions = || (0..r.count()).map(|_| r.u32()).collect();
        Some(Self {
            open: flags & OPEN != 0,
            quiet: flags & QUIET != 0,
            refers: flags & REFERS != 0,
            owned: positions(),
            kept: positions(),
            notes,
        })
    }
}

/// Has the recording that runs on this thread read what each of `answers`
/// did, a note once.
fn read_all<'d>(answers: impl Iterator<Item = &'d Does>) {
    let mut seen = HashSet::default();
    for note in answers.flat_map(|does| &does.notes) {
        if seen.insert(Arc::as_ptr(note)) {
            note.read();
        }
    }
}

/// One body whose calls emission asks about.
struct Asked {
    /// Its calls, each with the place of its site.
    calls: Vec<(u32, usize)>,
    /// Those of its sites that are asked what they write, by their places in
    /// that job.
    writes: HashMap<usize, usize>,
}

impl Asked {
    /// Its sites, each once.
    fn sites(&self) -> HashSet<usize> {
        self.calls.iter().map(|&(_, at)| at).collect()
    }

    /// Its calls' part of `does`, and of `writes` where its sites were asked
    /// apart what they write, whose reads the recording on this thread has.
    fn told(&self, does: &[Does], writes: &[Does]) -> BodyCalls {
        read_all(self.sites().into_iter().map(|at| &does[at]));
        read_all(self.writes.values().map(|&at| &writes[at]));
        let mut out = BodyCalls::default();
        for &(i, at) in &self.calls {
            let site = &does[at];
            out.owned.extend(site.owned.iter().map(|&k| (i, k)));
            out.kept.extend(site.kept.iter().map(|&k| (i, k)));
            if site.quiet || self.writes.get(&at).is_some_and(|&at| writes[at].quiet) {
                out.quiet.push(i);
            }
        }
        out
    }
}

impl Env<'_> {
    /// What each of `sites` does, in their order. No recording has read what
    /// the answers did ([`read_all`]).
    fn answers(&self, asked: u8, sites: &Sites) -> StageResult<Vec<Does>> {
        let sites = &sites.distinct;
        if sites.is_empty() {
            return Ok(Vec::new());
        }
        crate::work::site_job();
        self.sites_job(
            |w| {
                let mut tables = self.blank(w);
                let words: Option<Vec<_>> = (sites.iter())
                    .map(|(runs, _)| match runs {
                        Runs::Value(ty) => Some(vec![tables.ty(*ty).ok()?]),
                        Runs::Callee(callee, _) => callee_words(&mut tables, callee),
                    })
                    .collect();
                let words = words.ok_or("a callee has no wire form")?;
                w.tell(tables.finish());
                w.u8(asked);
                w.len_of(sites);
                for ((runs, n), words) in sites.iter().zip(words) {
                    w.u8(match runs {
                        Runs::Value(_) => 0,
                        Runs::Callee(_, true) => 1,
                        Runs::Callee(_, false) => 2,
                    });
                    w.u32(*n);
                    for word in words {
                        w.u32(word);
                    }
                }
                Ok(())
            },
            |r, notes| sites.iter().map(|_| Does::read(r, notes)).collect(),
        )
    }

    /// What emission reads of the calls of each of `bodies`; `named`: the
    /// build names its counts. `each` is given what makes a body's, in their
    /// order, which records what the body's answers read and no other's.
    ///
    /// # Errors
    /// The stage failed.
    pub(in super::super) fn body_calls(
        &self,
        bodies: &[&Body],
        named: bool,
        each: &mut dyn FnMut(&mut dyn FnMut() -> BodyCalls),
    ) -> StageResult<()> {
        let mut sites = Sites::default();
        let mut asked: Vec<Asked> = (bodies.iter())
            .map(|body| Asked {
                calls: sites.add(body, |_| true),
                writes: HashMap::default(),
            })
            .collect();
        let does = self.answers(if named { COUNTS } else { 0 }, &sites)?;
        // Only a short loan of a pointer's target and the reason of a copy
        // depend on what a call writes, so no other body asks or reads it.
        let mut writing = Sites::default();
        if !named {
            for body in &mut asked {
                let own = body.sites();
                if !own.iter().any(|&at| does[at].refers) {
                    continue;
                }
                for at in own {
                    let site = &sites.distinct[at];
                    if matches!(site.0, Runs::Callee(_, true)) {
                        body.writes.insert(at, writing.place(site.clone()));
                    }
                }
            }
        }
        let writes = self.answers(WRITES, &writing)?;
        for body in &asked {
            each(&mut || body.told(&does, &writes));
        }
        Ok(())
    }

    /// Each trait method and argument that generated bodies `bodies` pass
    /// with a count at a receiver that stays open.
    ///
    /// # Errors
    /// The stage failed.
    pub(super) fn unnamed_calls<'b>(
        &self,
        bodies: impl Iterator<Item = &'b Body>,
    ) -> StageResult<HashSet<(DefId, u32)>> {
        let mut sites = Sites::default();
        for body in bodies {
            sites.add(body, |runs| {
                matches!(runs, Runs::Callee(Callee::TraitMethod { .. }, true))
            });
        }
        let answers = self.answers(0, &sites)?;
        read_all(answers.iter());
        let mut out = HashSet::default();
        for ((runs, _), does) in sites.distinct.iter().zip(&answers) {
            if let Runs::Callee(Callee::TraitMethod { method, .. }, _) = runs
                && does.open
            {
                out.extend(does.owned.iter().map(|&k| (*method, k)));
            }
        }
        Ok(out)
    }

    /// Each argument a call of `body` may keep past it, as (call, argument
    /// value): stored, captured or returned by the callee. Any of a function
    /// value's call, whose callee is unknown. A constant argument is no
    /// value.
    ///
    /// # Errors
    /// The stage failed.
    pub(in super::super) fn kept_args(&self, body: &Body) -> StageResult<Vec<(u32, u32)>> {
        let mut sites = Sites::default();
        let calls = sites.add(body, |runs| matches!(runs, Runs::Callee(_, true)));
        let answers = self.answers(KEEPS, &sites)?;
        read_all(answers.iter());
        let mut calls = calls.iter().peekable();
        let mut out = Vec::new();
        for i in 0..body.len() {
            let args = body.call_args(i);
            if body.tags[i] == Tag::CallValue {
                out.extend(args.iter().map(|&v| (u32_of(i), v)));
            }
            if let Some(&(_, at)) = calls.next_if(|(call, _)| *call == u32_of(i)) {
                let kept = &answers[at].kept;
                out.extend(kept.iter().map(|&k| (u32_of(i), args[k as usize])));
            }
        }
        out.retain(|&(_, v)| hd_tir::ir::Ref(v).as_inst().is_some());
        Ok(out)
    }
}
