//! What the calls of a finished body do with counts and memory, asked of the
//! optimizer's stage (`selfhost/src/program/sites.hd`): emission's lists
//! ([`BodyCalls`]), what a call of open code moves in ([`super::program`]),
//! and the function values a call keeps, which the `own` view shows.
//!
//! Cost: one pass over a body's rows and one job, which names each distinct
//! callee once; none for a body that calls nothing.

use hd_base::wire::Reader;
use hd_base::{DefId, HashMap, HashSet, StageResult};
use hd_tir::ir::{Body, Callee, Tag, u32_of};
use hd_types::Ty;
use hd_wasm::BodyCalls;

use super::super::Env;
use super::super::opt_answers::callee_words;

/// What a job asks beside the arguments that move in.
const COUNTS: u8 = 1;
const KEEPS: u8 = 2;

/// What an answer says of its site.
const OPEN: u8 = 1;
const QUIET: u8 = 2;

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
    /// The arguments whose counts move in.
    owned: Vec<u32>,
    /// Those of a function value's that stay with the caller all the same,
    /// or those a call keeps.
    kept: Vec<u32>,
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
            let distinct = &mut self.distinct;
            let site = (runs, u32_of(body.call_args(i).len()));
            let at = *self.places.entry(site).or_insert_with_key(|site| {
                distinct.push(site.clone());
                distinct.len() - 1
            });
            calls.push((u32_of(i), at));
        }
        calls
    }
}

impl Does {
    fn read(r: &mut Reader<'_>) -> Self {
        let flags = r.u8();
        let mut positions = || (0..r.count()).map(|_| r.u32()).collect();
        Self {
            open: flags & OPEN != 0,
            quiet: flags & QUIET != 0,
            owned: positions(),
            kept: positions(),
        }
    }
}

impl Env<'_> {
    /// What each of `sites` does, in their order.
    fn answers(&self, asked: u8, sites: &Sites) -> StageResult<Vec<Does>> {
        let sites = &sites.distinct;
        if sites.is_empty() {
            return Ok(Vec::new());
        }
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
            |r| Some(sites.iter().map(|_| Does::read(r)).collect()),
        )
    }

    /// What emission reads of `body`'s calls; `named`: the build names its
    /// counts.
    ///
    /// # Errors
    /// The stage failed.
    pub(in super::super) fn body_calls(&self, body: &Body, named: bool) -> StageResult<BodyCalls> {
        let mut sites = Sites::default();
        let calls = sites.add(body, |_| true);
        let answers = self.answers(if named { COUNTS } else { 0 }, &sites)?;
        let mut out = BodyCalls::default();
        for (i, at) in calls {
            let does = &answers[at];
            out.owned.extend(does.owned.iter().map(|&k| (i, k)));
            out.kept.extend(does.kept.iter().map(|&k| (i, k)));
            if does.quiet {
                out.quiet.push(i);
            }
        }
        Ok(out)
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
