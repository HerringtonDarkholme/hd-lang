//! The body's deferred work. Like rustc's solve/fulfill.rs, take a stable
//! batch and keep stalled goals for another pass. hd also schedules type
//! defaults and TIR edits, whose order is observable in diagnostics.
use super::{
    Callee, Ck, Code, DefId, Defaults, NodeRefIdx, PendingGoal, Ref, RegionSource, StageResult, Ty,
    TyData, Waiting,
};
use crate::results::Wait;

#[derive(Clone, PartialEq)]
pub(crate) enum Deferred {
    BoundParam(Ty, NodeRefIdx, bool),
    RefParam(Ty, Option<Ty>, NodeRefIdx),
    Never(Ty),
    Goal(PendingGoal),
    CallParam(Ty, NodeRefIdx),
    AssocSelf(Ty, NodeRefIdx),
    IntegerWrite(Ty, Ref, Option<DefId>),
    Conversion(Ref, Ty, Ty),
    Row(Wait),
}

/// Stable order within a phase is insertion order. Only the body runs
/// all the defaulting barriers. A row waits until after TIR finalization.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    Held = 1,
    Constants,
    Bounds,
    References,
    Early,
    Never,
    Proofs,
    Calls,
    SelfType,
    Derived,
    Integers,
    Conversions,
    Rows,
}

use Phase::{
    Bounds, Calls, Constants, Conversions, Derived, Early, Held, Integers, Never, Proofs,
    References, Rows, SelfType,
};

pub(crate) const BODY: &[Phase] = &[
    Held,
    Constants,
    Bounds,
    References,
    Never,
    Proofs,
    Calls,
    SelfType,
    Derived,
    Integers,
    Conversions,
];
pub(crate) const STATEMENT: &[Phase] = &[Bounds, References, Early];
pub(crate) const PARAMETERS: &[Phase] = &[Bounds, References];

impl Deferred {
    fn phase(&self) -> Phase {
        #[cfg(feature = "testing")]
        crate::testing::phase_visit();
        match self {
            Self::BoundParam(..) => Bounds,
            Self::RefParam(..) => References,
            Self::Never(..) => Never,
            Self::Goal(..) => Proofs,
            Self::CallParam(..) => Calls,
            Self::AssocSelf(..) => SelfType,
            Self::IntegerWrite(..) => Integers,
            Self::Conversion(..) => Conversions,
            Self::Row(..) => Rows,
        }
    }
}

impl Ck<'_, '_> {
    pub(crate) fn defer(&mut self, item: Deferred) {
        self.spec.deferred_mut().push(item);
    }

    pub(crate) fn defer_goal(&mut self, goal: PendingGoal) {
        self.defer(Deferred::Goal(goal));
    }

    pub(crate) fn goals(&self, start: usize) -> impl Iterator<Item = &PendingGoal> {
        self.spec.deferred[start..].iter().filter_map(|d| match d {
            Deferred::Goal(g) => Some(g),
            _ => None,
        })
    }

    /// Locate the first proof a requirement emitted, skipping interleaved
    /// parameter and lowering work.
    pub(crate) fn first_goal(&self, start: usize) -> Option<usize> {
        (start..self.spec.deferred.len())
            .find(|&i| matches!(self.spec.deferred[i], Deferred::Goal(_)))
    }

    /// Cost: fixed phase scans of the suffix. Only stalled proofs retry.
    pub(crate) fn fulfill(&mut self, start: usize, phases: &[Phase]) -> StageResult<()> {
        let pool = self.pool();
        let mut batch = Vec::new();
        for &phase in phases {
            let target = match phase {
                Held => {
                    // A unique impl can fix a literal before defaulting.
                    for i in start..self.spec.deferred.len() {
                        if let Deferred::Goal(g) = self.spec.deferred[i]
                            && matches!(g.kind, Waiting::Bound { .. })
                            && matches!(g.region_source, Some(RegionSource::Bound(..)))
                        {
                            self.single_impl_fixes(g.tref);
                        }
                    }
                    let held: hd_base::HashSet<_> = self
                        .goals(start)
                        .flat_map(|g| self.goal_results(g))
                        .collect();
                    if held.is_empty() {
                        continue;
                    }
                    self.close_literals_but(0, &held);
                    Proofs
                }
                Constants => {
                    for i in 0..self.b.body().consts.len() {
                        let ty = self.b.body().consts[i].0;
                        let settled = self.zonk(ty);
                        self.b.body_mut().consts[i].0 = settled;
                    }
                    continue;
                }
                Early => {
                    if !self
                        .goals(start)
                        .any(|g| !matches!(g.kind, Waiting::Bound { .. }))
                    {
                        continue;
                    }
                    Proofs
                }
                Proofs => {
                    self.take_literal_defaults(None);
                    Proofs
                }
                Derived => {
                    self.opt_in_obligations()?;
                    self.tuple_plan_steps()?;
                    continue;
                }
                other => other,
            };
            self.spec
                .deferred_mut()
                .extract_into(start, &mut batch, |entry| entry.phase() == target);
            if phase == References {
                // Apply every default before diagnosing any unsolved parameter.
                for entry in &batch {
                    if let Deferred::RefParam(v, Some(d), _) = *entry
                        && self.unsolved(v)
                    {
                        let _ = self.infer.unify(pool, v, d);
                    }
                }
            }
            let here = self.at;
            let mut reported = None;
            let mut never = None;
            let mut rows = Vec::new();
            let mut defaults = if phase == Proofs {
                Defaults::Receiver
            } else {
                Defaults::None
            };
            while !batch.is_empty() {
                // Each productive round removes at least one proof. The
                // two no-progress rounds switch to all defaults and stop.
                // Only the suffix added by this round is eligible again.
                let retry_start = self.spec.deferred.len();
                let mut settled = false;
                for entry in batch.drain(..) {
                    match entry {
                        Deferred::Goal(g) => {
                            if defaults == Defaults::None && matches!(g.kind, Waiting::Bound { .. })
                                || !self.settle_goal(g, defaults, true)?
                            {
                                self.defer_goal(g);
                            } else {
                                settled = true;
                            }
                        }
                        Deferred::BoundParam(v, at, several) => {
                            if !self.unsolved(v) {
                                continue;
                            }
                            let node = self.cx.src.parse.tree.node(at);
                            if several {
                                self.err(Code::AmbiguousType, node, "a type argument has several instantiations through its bound; write it explicitly");
                            } else {
                                self.err(Code::CannotInferType, node, "a type argument named only in bounds has no solution; write it explicitly");
                            }
                            self.infer
                                .rebind(pool, self.infer.shallow(pool, v), Ty::POISON);
                        }
                        Deferred::RefParam(v, _, at)
                        | Deferred::CallParam(v, at)
                        | Deferred::AssocSelf(v, at) => {
                            if !self.unsolved(v) {
                                continue;
                            }
                            let root = self.infer.shallow(pool, v);
                            if phase == References
                                && never
                                    .get_or_insert_with(|| self.never_roots())
                                    .contains(&root)
                            {
                                continue;
                            }
                            if reported != Some(at) {
                                reported = Some(at);
                                self.missing_parameter(at, phase);
                            }
                            self.infer.rebind(pool, root, Ty::POISON);
                        }
                        Deferred::Never(v) => {
                            if matches!(pool.get(self.infer.shallow(pool, v)), TyData::Infer(_)) {
                                let _ = self.infer.unify(pool, v, Ty::NEVER);
                            }
                        }
                        Deferred::IntegerWrite(class, r, unsigned) => {
                            if !matches!(pool.get(self.zonk(class)), TyData::Prim(p) if p.is_unsigned())
                            {
                                continue;
                            }
                            let i = r.0 as usize;
                            let body = self.b.body_mut();
                            let Some(def) = unsigned else {
                                body.ty[i] = Ty::prim(hd_types::Prim::U64);
                                continue;
                            };
                            let at = body.data[i][0] as usize + 1;
                            let words = Callee::Item {
                                def,
                                targs: hd_types::TyList::EMPTY,
                            }
                            .words();
                            body.extra[at..at + words.len()].copy_from_slice(&words);
                        }
                        Deferred::Conversion(c, got, want) => {
                            let (got, want) = (self.zonk(got), self.zonk(want));
                            if got == want || pool.has_poison(got) || pool.has_poison(want) {
                                continue;
                            }
                            // An open read's row decides it when the body
                            // is taken.
                            if self.proxies.has_reads()
                                && (pool.has_param(got) || pool.has_param(want))
                            {
                                self.late_conversions.push((c.0, got, want));
                                continue;
                            }
                            let kind = Self::conversion_kind(pool, got, want);
                            let body = self.b.body_mut();
                            let at = body.data[c.0 as usize][1] as usize + 1;
                            body.extra[at] = kind as u32;
                        }
                        Deferred::Row(w) => rows.push(w),
                    }
                }
                if defaults == Defaults::None {
                    break;
                }
                self.spec
                    .deferred_mut()
                    .extract_into(retry_start, &mut batch, |entry| entry.phase() == Proofs);
                if !settled {
                    if defaults == Defaults::All {
                        for entry in batch.drain(..) {
                            if let Deferred::Goal(g) = entry
                                && let Waiting::Call { method } = g.kind
                            {
                                self.ambiguous_call(g, method)?;
                            }
                        }
                        break;
                    }
                    defaults = Defaults::All;
                }
            }
            if target != phase {
                self.move_to(here);
            }
            if phase == Rows {
                let open = self.open_rows(rows);
                let item = self.b.body().item;
                crate::results::add_waits(self.cx, item, open);
            }
        }
        Ok(())
    }

    /// Built lazily for a reference batch with unsolved arguments.
    /// Only a parameter that saw a diverging argument can still wait.
    fn never_roots(&self) -> hd_base::HashSet<Ty> {
        let pool = self.pool();
        self.spec
            .deferred
            .iter()
            .filter_map(|d| match d {
                Deferred::Never(w) => Some(self.infer.shallow(pool, *w)),
                _ => None,
            })
            .collect()
    }

    /// Suppress a second diagnostic inside an already rejected use.
    fn missing_parameter(&mut self, at: NodeRefIdx, phase: Phase) {
        let node = self.cx.src.parse.tree.node(at);
        let span = self.cx.src.span(node);
        let failed = (0..self.diags.len()).any(|i| {
            let cover = self.diags.primary[i];
            self.diags.severity[i] == hd_diag::Severity::Error
                && cover.file == span.file
                && span.lo <= cover.lo
                && cover.hi <= span.hi
        });
        if !failed {
            let message = if phase == SelfType {
                "this call leaves `Self` undetermined; write `Type::f(args)` or `T::f(args)` instead"
            } else {
                "a type argument here has no solution; write it explicitly or give an expected type"
            };
            self.err(Code::CannotInferType, node, message);
        }
    }
}
