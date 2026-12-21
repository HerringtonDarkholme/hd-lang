//! Trials and the choices made by them (`crates/hd_check/DESIGN.md` (type checking) §2.4 steps 7 to
//! 9, §2.5 "The instantiation choice", §3.5): a checkpoint of every piece
//! of body state a check can change, exact rollback, the instantiation
//! choice of a method call among the candidates of an `Instantiations`
//! goal, and call inference through a bound.

use hd_base::{DefId, HashSet, LocalId, NotImplemented, Stage, StageResult};
use hd_diag::{Code, DiagMark};
use hd_resolve::FnSig;
use hd_syntax::{NodeRef, SyntaxKind};
use hd_tir::ir::{ChoiceKind, NONE, Ref, TirCheckpoint};
use hd_types::AdtId;
use hd_types::solver::{
    Answer, Candidate, Goal, ImplOrigin, ImplTable, Impls, Instantiations, TraitRef, plan_goals,
    positional_goals,
};
use hd_types::unify::TrialMark;
use hd_types::{ParamRef, Ty, TyData, TyList, VarKind};

use crate::body::{Ck, ExpectPosition, RowFrame};
use crate::call::{Args, TraitTarget};

/// Puts back a map entry as it was: `was`, or none.
fn restore<K: Eq + std::hash::Hash, V>(map: &mut hd_base::HashMap<K, V>, k: K, was: Option<V>) {
    match was {
        Some(v) => {
            map.insert(k, v);
        }
        None => {
            map.remove(&k);
        }
    }
}

/// One change to body state that is written in place, logged while a
/// checkpoint is open so that rollback undoes it (rule TC-5): the old
/// value, or what was added.
pub(crate) enum BodyUndo {
    /// A local's flags before bits were set in them.
    Flags(LocalId, u16),
    /// A global read added to the init facts.
    Read(DefId),
    /// A function call added to the init facts.
    Call(DefId),
    /// A dispatch key added to the init facts.
    Dispatch(DefId),
    /// A reassigned top-level binding added to the init facts.
    Write(DefId),
    /// A binding added to the possibly-uninitialized set.
    UninitAdded(LocalId),
    /// A binding removed from the possibly-uninitialized set.
    UninitRemoved(LocalId),
    /// The possibly-uninitialized set before it was replaced.
    Uninit(HashSet<LocalId>),
    /// A key pushed to the used keys of the row frame at this index.
    RowKey(usize),
    /// A row parameter pushed to the used row of the frame at this index.
    RowParam(usize),
    /// An edge pushed to the inferred row frame at this index.
    RowEdge(usize),
    /// A captured-reference diagnostic first recorded by this trial.
    RefCaptured(LocalId),
    /// A scoped closure literal first recorded by this trial.
    ScopedClosure(hd_base::NodeIdx),
    /// A bound receiver's escape first reported by this trial.
    BoundEscape(u32),
    /// A projection's cycle or depth error first reported by this trial.
    NormReported(Ty),
    /// A use's `trait-resolution-depth` first reported by this trial.
    DepthAt(u32, u32),
    /// A `box(e)` reference first recorded by this trial: its instruction
    /// is gone after the rollback, and a later one may take its index.
    Boxed(u32),
    /// Whether the body read a poisoned name, before a read set it.
    ReadPoisonName(bool),
    /// The statement-form binding being checked, before a statement set it.
    StmtBinding(Option<hd_base::NodeIdx>),
    /// A literal class first recorded as taking the `usize` default: the
    /// rollback frees the class's variables for reuse.
    FellBack(u32),
    /// A closure's first changed capture, as it was before this trial.
    ClosureWrite(hd_base::NodeIdx, Option<LocalId>),
    /// The function a node named, as it was before this trial: a trial
    /// of another candidate may name another.
    NamedFn((u32, u32), Option<DefId>),
    /// The bound a function type was called as, as it was before this
    /// trial: the type may hold the trial's variables.
    FnBound(Ty, Option<Ty>),
    /// A written type first recorded by this trial.
    DeclaredTy(Ty),
    /// A generic local function's entry, as it was before this trial.
    LocalGeneric(LocalId, Option<crate::local::LocalGeneric>),
    /// A span pushed to the absorbed spans.
    Absorbed,
    /// A crossing parameter's allowed use first recorded by this trial.
    CrossingUse(hd_base::NodeIdx),
    /// A local first bound with `using` by this trial.
    UsingLocal,
    /// A guard binding's view pushed by this trial.
    GuardBinding,
    /// A match guard pushed by this trial.
    MatchGuard,
    /// A global store's value pushed by this trial.
    GlobalValue,
}

/// Everything a trial may change, as lengths and a mark in the undo log
/// (rule TC-5): append-only columns are truncated, the inference table is
/// unwound and loses the trial's variables, the in-place changes are
/// undone from the log, and the stacks must be as deep as they were. No
/// body state is copied, so a checkpoint costs the same in any body.
pub(crate) struct Checkpoint {
    tir: TirCheckpoint,
    infer: TrialMark,
    diags: DiagMark,
    pending: usize,
    reported_bounds: usize,
    report_origins: usize,
    receiver_cause_used: bool,
    annotation_payload: Option<hd_base::NodeIdx>,
    initializer_type: Option<hd_base::NodeIdx>,
    region_uses: usize,
    marker_uses: usize,
    tool_facts: crate::comparison::FactsMark,
    mut_bindings: usize,
    ref_taken: usize,
    lit_nodes: usize,
    overflow_lits: usize,
    neg_nodes: usize,
    user_locals: usize,
    mut_locals: usize,
    mut_params: usize,
    changed_locals: usize,
    local_ref_call_targs: usize,
    written_log: usize,
    assoc_self: usize,
    row_banks: usize,
    row_sources: usize,
    local_rows: Option<crate::local_rows::Mark>,
    next_gen: u16,
    pre_args: usize,
    open_params: usize,
    ref_params: usize,
    call_params: usize,
    joins: usize,
    row_waits: usize,
    undo: usize,
    bound: usize,
    opaque_rets: usize,
    strict_rets: usize,
    recursive_returns: usize,
    clauses: usize,
    depths: [usize; 6],
    crossing_closures: usize,
    /// `never_args` names the trial's variables, which the rollback frees
    /// for reuse: a stale entry would make a later variable `never`.
    never_args: usize,
    structure_calls: usize,
    /// The receiver root waiting for its check: a trial that takes it
    /// leaves it waiting.
    place_root: Option<(hd_base::NodeIdx, (Ref, Ty))>,
    /// What a condition checked just before the trial leaves for its
    /// consumer: a trial between the two leaves it as it found it.
    cond_flow: Option<crate::init::CondFlow>,
    /// The checked fields as the checkpoint found them, which a rollback
    /// must restore (`crate::restored`); `None` once the trial stopped
    /// with "not implemented", whose body is abandoned.
    #[cfg(debug_assertions)]
    restored: Option<crate::restored::Restorable>,
}

impl Ck<'_, '_> {
    fn depths(&self) -> [usize; 6] {
        [
            self.scopes.len(),
            self.loops.len(),
            self.subs.len(),
            self.suspends.len(),
            self.rets.len(),
            self.rows.len(),
        ]
    }

    /// Logs an in-place change for the open checkpoints; nothing when
    /// none is open.
    pub(crate) fn log_undo(&mut self, u: BodyUndo) {
        if self.open_trials > 0 {
            self.undo.push(u);
        }
    }

    /// Sets `bits` in a local's flags.
    pub(crate) fn add_flags(&mut self, l: LocalId, bits: u16) {
        let old = self.b.body_mut().local_flags[l.idx()];
        if old | bits != old {
            self.b.body_mut().local_flags[l.idx()] = old | bits;
            self.log_undo(BodyUndo::Flags(l, old));
        }
    }

    /// Records that the body reads the global `d` (module initialization).
    pub(crate) fn fact_read(&mut self, d: DefId) {
        if self.facts.reads.insert(d) {
            self.log_undo(BodyUndo::Read(d));
        }
    }

    /// Records that the body reassigns the top-level binding `d`.
    pub(crate) fn fact_write(&mut self, d: DefId) {
        if self.facts.writes.insert(d) {
            self.log_undo(BodyUndo::Write(d));
        }
    }

    /// Records that the body calls or references the function `d`.
    pub(crate) fn fact_call(&mut self, d: DefId) {
        if self.facts.calls.insert(d) {
            self.log_undo(BodyUndo::Call(d));
        }
    }

    /// Records that the body calls through the dispatch key `key`
    /// ([`crate::init::InitFacts::dispatch`]).
    pub(crate) fn fact_dispatch(&mut self, key: DefId) {
        if self.facts.dispatch.insert(key) {
            self.log_undo(BodyUndo::Dispatch(key));
        }
    }

    /// Replaces the possibly-uninitialized set.
    pub(crate) fn set_uninit(&mut self, s: HashSet<LocalId>) {
        let old = std::mem::replace(&mut self.uninit, s);
        self.log_undo(BodyUndo::Uninit(old));
    }

    /// Replaces the possibly-uninitialized set and returns the old one.
    /// Inside a trial the log keeps a copy of it, as large as the set.
    pub(crate) fn replace_uninit(&mut self, s: HashSet<LocalId>) -> HashSet<LocalId> {
        let old = std::mem::replace(&mut self.uninit, s);
        if self.open_trials > 0 {
            self.undo.push(BodyUndo::Uninit(old.clone()));
        }
        old
    }

    /// Adds a binding to the possibly-uninitialized set.
    pub(crate) fn uninit_insert(&mut self, l: LocalId) {
        if self.uninit.insert(l) {
            self.log_undo(BodyUndo::UninitAdded(l));
        }
    }

    /// Removes a binding from the possibly-uninitialized set: whether it
    /// was there.
    pub(crate) fn uninit_remove(&mut self, l: LocalId) -> bool {
        let was = self.uninit.remove(&l);
        if was {
            self.log_undo(BodyUndo::UninitRemoved(l));
        }
        was
    }

    /// Records that the body read a poisoned name.
    pub(crate) fn note_poison_read(&mut self) {
        if !self.read_poison_name {
            self.read_poison_name = true;
            self.log_undo(BodyUndo::ReadPoisonName(false));
        }
    }

    /// Sets the statement-form binding being checked.
    pub(crate) fn set_stmt_binding(&mut self, at: Option<hd_base::NodeIdx>) {
        let old = std::mem::replace(&mut self.stmt_binding, at);
        if old != at {
            self.log_undo(BodyUndo::StmtBinding(old));
        }
    }

    /// Records that literal class `class` took the `usize` default.
    pub(crate) fn note_fell_back(&mut self, class: u32) {
        if self.fell_back.insert(class) {
            self.log_undo(BodyUndo::FellBack(class));
        }
    }

    /// Records the first captured local closure `at` changes.
    pub(crate) fn note_closure_write(&mut self, at: hd_base::NodeIdx, l: LocalId) {
        let old = self.closure_writes.insert(at, l);
        if old != Some(l) {
            self.log_undo(BodyUndo::ClosureWrite(at, old));
        }
    }

    /// Records the function the node spanning `span` names.
    pub(crate) fn note_named_fn(&mut self, span: (u32, u32), def: DefId) {
        let old = self.named_fns.insert(span, def);
        if old != Some(def) {
            self.log_undo(BodyUndo::NamedFn(span, old));
        }
    }

    /// Records the bound function type `ft` is called as.
    pub(crate) fn note_fn_bound(&mut self, ft: Ty, bound: Ty) {
        let old = self.fn_bounds.insert(ft, bound);
        if old != Some(bound) {
            self.log_undo(BodyUndo::FnBound(ft, old));
        }
    }

    /// Records a type the body writes.
    pub(crate) fn note_declared_ty(&mut self, t: Ty) {
        if self.declared_tys.insert(t) {
            self.log_undo(BodyUndo::DeclaredTy(t));
        }
    }

    /// Sets generic local function `l`'s entry.
    pub(crate) fn set_local_generic(&mut self, l: LocalId, g: crate::local::LocalGeneric) {
        let old = self.local_generics.insert(l, g);
        if self.open_trials > 0 {
            self.undo.push(BodyUndo::LocalGeneric(l, old));
        }
    }

    /// Records the const inputs of generic local function `l`, which do
    /// not depend on its instantiation.
    pub(crate) fn set_const_inputs(&mut self, l: LocalId, named: std::sync::Arc<[bool]>) {
        let Some(entry) = self.local_generics.get_mut(&l) else {
            return;
        };
        if self.open_trials > 0 {
            let old = entry.clone();
            self.undo.push(BodyUndo::LocalGeneric(l, Some(old)));
        }
        if let Some(entry) = self.local_generics.get_mut(&l) {
            entry.const_inputs = Some(named);
        }
    }

    /// Records a span checked against a poisoned expected type.
    pub(crate) fn note_absorbed(&mut self, span: hd_base::Span) {
        self.absorbed.push(span);
        self.log_undo(BodyUndo::Absorbed);
    }

    /// Records a node where reading a crossing parameter is allowed.
    pub(crate) fn note_crossing_use(&mut self, at: hd_base::NodeIdx) {
        if self.crossing_uses.insert(at) {
            self.log_undo(BodyUndo::CrossingUse(at));
        }
    }

    /// Records a local bound with `using`.
    pub(crate) fn note_using_local(&mut self, l: LocalId) {
        let before = self.using_locals.len();
        self.using_locals.push(l);
        if self.using_locals.len() > before {
            self.log_undo(BodyUndo::UsingLocal);
        }
    }

    /// Records the view a guarded arm's binding has while its guard runs.
    pub(crate) fn note_guard_binding(&mut self, v: crate::body::GuardView) {
        self.guard_bindings.push(v);
        self.log_undo(BodyUndo::GuardBinding);
    }

    /// Records a match guard and the value its match reads.
    pub(crate) fn note_match_guard(&mut self, g: crate::body::MatchGuard) {
        self.match_guards.push(g);
        self.log_undo(BodyUndo::MatchGuard);
    }

    /// Records a global store's value, which has no annotation.
    pub(crate) fn note_global_value(&mut self, v: Ref) {
        self.global_values.push(v);
        self.log_undo(BodyUndo::GlobalValue);
    }

    /// Undoes the logged changes after `mark`, newest first. A change to
    /// a local or a row frame made after the checkpoint is gone with it.
    fn undo_to(&mut self, mark: usize) {
        while self.undo.len() > mark {
            let Some(u) = self.undo.pop() else { break };
            match u {
                BodyUndo::Flags(l, f) => {
                    if let Some(x) = self.b.body_mut().local_flags.get_mut(l.idx()) {
                        *x = f;
                    }
                }
                BodyUndo::Read(d) => {
                    self.facts.reads.remove(&d);
                }
                BodyUndo::RefCaptured(l) => {
                    self.ref_captured.remove(&l);
                }
                BodyUndo::ScopedClosure(n) => {
                    self.scoped_closures.remove(&n);
                }
                BodyUndo::BoundEscape(lo) => {
                    self.bound_escapes.remove(&lo);
                }
                BodyUndo::NormReported(t) => {
                    self.norm_reported.remove(&t);
                }
                BodyUndo::DepthAt(lo, hi) => {
                    self.depth_at.remove(&(lo, hi));
                }
                BodyUndo::Boxed(r) => {
                    self.boxes.remove(&r);
                }
                BodyUndo::ReadPoisonName(was) => self.read_poison_name = was,
                BodyUndo::StmtBinding(was) => self.stmt_binding = was,
                BodyUndo::FellBack(class) => {
                    self.fell_back.remove(&class);
                }
                BodyUndo::ClosureWrite(at, was) => restore(&mut self.closure_writes, at, was),
                BodyUndo::NamedFn(span, was) => restore(&mut self.named_fns, span, was),
                BodyUndo::FnBound(ft, was) => restore(&mut self.fn_bounds, ft, was),
                BodyUndo::DeclaredTy(t) => {
                    self.declared_tys.remove(&t);
                }
                BodyUndo::LocalGeneric(l, was) => restore(&mut self.local_generics, l, was),
                BodyUndo::Absorbed => {
                    self.absorbed.pop();
                }
                BodyUndo::CrossingUse(at) => {
                    self.crossing_uses.remove(&at);
                }
                BodyUndo::UsingLocal => {
                    let len = self.using_locals.len();
                    self.using_locals.truncate(len.saturating_sub(1));
                }
                BodyUndo::GuardBinding => {
                    self.guard_bindings.pop();
                }
                BodyUndo::MatchGuard => {
                    self.match_guards.pop();
                }
                BodyUndo::GlobalValue => {
                    self.global_values.pop();
                }
                BodyUndo::Call(d) => {
                    self.facts.calls.remove(&d);
                }
                BodyUndo::Dispatch(d) => {
                    self.facts.dispatch.remove(&d);
                }
                BodyUndo::Write(d) => {
                    self.facts.writes.remove(&d);
                }
                BodyUndo::UninitAdded(l) => {
                    self.uninit.remove(&l);
                }
                BodyUndo::UninitRemoved(l) => {
                    self.uninit.insert(l);
                }
                BodyUndo::Uninit(s) => self.uninit = s,
                BodyUndo::RowKey(i) | BodyUndo::RowParam(i) | BodyUndo::RowEdge(i) => {
                    let Some(frame) = self.rows.get_mut(i) else {
                        continue;
                    };
                    match (u, frame) {
                        (
                            BodyUndo::RowKey(_),
                            RowFrame::Closure { used, .. }
                            | RowFrame::Inferred { used, .. }
                            | RowFrame::Profile { used, .. },
                        ) => {
                            used.keys.pop();
                        }
                        (
                            BodyUndo::RowParam(_),
                            RowFrame::Closure { used, .. } | RowFrame::Inferred { used, .. },
                        ) => {
                            used.params.pop();
                        }
                        (BodyUndo::RowEdge(_), RowFrame::Inferred { edges, .. }) => {
                            edges.pop();
                        }
                        _ => debug_assert!(false, "a row undo for a frame of another kind"),
                    }
                }
            }
        }
    }

    /// Closes a checkpoint; with none left open, nothing can roll back
    /// and the log is emptied.
    fn close_checkpoint(&mut self, _: Checkpoint) {
        self.open_trials = self.open_trials.saturating_sub(1);
        if self.open_trials == 0 {
            self.undo.clear();
            self.report_origins.committed();
        }
    }

    pub(crate) fn checkpoint(&mut self) -> Checkpoint {
        let tir = self.b.checkpoint();
        self.open_trials += 1;
        Checkpoint {
            tir,
            infer: self.infer.trial_mark(),
            diags: self.diags.mark(),
            pending: self.pending.len(),
            reported_bounds: self.reported_bounds.mark(),
            report_origins: self.report_origins.mark(),
            receiver_cause_used: self.receiver_cause_used,
            annotation_payload: self.annotation_payload,
            initializer_type: self.initializer_type,
            region_uses: self.region_uses.len(),
            marker_uses: self.marker_uses.len(),
            tool_facts: self.tool_facts.mark(),
            mut_bindings: self.mut_bindings.len(),
            ref_taken: self.ref_taken.len(),
            lit_nodes: self.lit_nodes.len(),
            overflow_lits: self.overflow_lits.len(),
            neg_nodes: self.neg_nodes.len(),
            user_locals: self.user_locals.len(),
            mut_locals: self.mut_locals.len(),
            mut_params: self.mut_params.len(),
            changed_locals: self.changed_locals.len(),
            local_ref_call_targs: self.local_ref_call_targs.len(),
            written_log: self.written_log.len(),
            assoc_self: self.assoc_self.len(),
            row_banks: self.row_banks.len(),
            row_sources: self.row_sources.len(),
            local_rows: self
                .local_rows
                .as_ref()
                .map(crate::local_rows::LocalRows::mark),
            next_gen: self.next_gen,
            pre_args: self.pre_args.len(),
            open_params: self.open_params.len(),
            ref_params: self.ref_params.len(),
            call_params: self.call_params.len(),
            joins: self.joins.mark(),
            row_waits: self.row_waits.len(),
            undo: self.undo.len(),
            bound: self.bound.len(),
            opaque_rets: self.opaque_rets.len(),
            strict_rets: self.strict_rets.len(),
            recursive_returns: self.recursive_returns.len(),
            clauses: self.env.len(),
            depths: self.depths(),
            crossing_closures: self.crossing_closures.len(),
            never_args: self.never_args.len(),
            structure_calls: self.structure_calls.len(),
            place_root: self.place_root,
            cond_flow: self.cond_flow.clone(),
            #[cfg(debug_assertions)]
            restored: Some(self.restorable()),
        }
    }

    pub(crate) fn commit(&mut self, c: Checkpoint) {
        self.close_checkpoint(c);
    }

    pub(crate) fn rollback(&mut self, mut c: Checkpoint) {
        let locals = c.tir.locals as usize;
        for i in (c.tir.locals..).take(self.b.body().local_ty.len() - locals) {
            let l = LocalId::from_raw(i);
            self.local_generics.remove(&l);
            self.local_forms.remove(&l);
            self.local_inits.remove(&l);
            self.ref_origins.remove(&l);
            self.ref_bound.remove(&l);
            self.ref_captured.remove(&l);
        }
        self.b.rollback(c.tir);
        let kept = self
            .open_integer_writes
            .partition_point(|(_, r, _)| r.0 < c.tir.insts);
        self.open_integer_writes.truncate(kept);
        let kept = self
            .open_coercions
            .partition_point(|(r, _, _)| r.0 < c.tir.insts);
        self.open_coercions.truncate(kept);
        self.tool_facts.truncate(c.tool_facts);
        self.comparison_tys
            .truncate(self.tool_facts.comparisons.len());
        self.mut_bindings.truncate(c.mut_bindings);
        self.ref_taken.truncate(c.ref_taken);
        self.mut_locals.truncate(c.mut_locals);
        self.mut_params.truncate(c.mut_params);
        self.changed_locals.truncate(c.changed_locals);
        self.local_ref_call_targs.truncate(c.local_ref_call_targs);
        // The trial's member-list slots name variables the rollback frees.
        for slot in self.written_log.drain(c.written_log..) {
            self.written_targs.remove(&slot);
        }
        self.assoc_self.truncate(c.assoc_self);
        self.row_banks.truncate(c.row_banks);
        self.row_sources.truncate(c.row_sources);
        self.next_gen = c.next_gen;
        if let Some(mark) = c.local_rows
            && let Some(rows) = &mut self.local_rows
        {
            rows.rollback(mark);
        }
        // A check that stopped with "not implemented" may leave frames
        // open; the body is abandoned then, so only shrink.
        self.rows.truncate(c.depths[5]);
        self.undo_to(c.undo);
        self.infer.rollback_trial(c.infer);
        self.diags.truncate(c.diags);
        self.pending.truncate(c.pending);
        self.reported_bounds.rollback(c.reported_bounds);
        self.report_origins.rollback(c.report_origins);
        self.receiver_cause_used = c.receiver_cause_used;
        self.annotation_payload = c.annotation_payload;
        self.initializer_type = c.initializer_type;
        self.region_uses.truncate(c.region_uses);
        self.marker_uses.truncate(c.marker_uses);
        self.lit_nodes.truncate(c.lit_nodes);
        self.overflow_lits.truncate(c.overflow_lits);
        self.neg_nodes.truncate(c.neg_nodes);
        self.user_locals.truncate(c.user_locals);
        self.pre_args.truncate(c.pre_args);
        self.open_params.truncate(c.open_params);
        self.ref_params.truncate(c.ref_params);
        self.call_params.truncate(c.call_params);
        self.joins.rollback(c.joins);
        self.row_waits.truncate(c.row_waits);
        self.bound.truncate(c.bound);
        self.opaque_rets.truncate(c.opaque_rets);
        self.strict_rets.truncate(c.strict_rets);
        self.recursive_returns.truncate(c.recursive_returns);
        self.env.truncate(c.clauses);
        self.crossing_closures.truncate(c.crossing_closures);
        self.never_args.truncate(c.never_args);
        self.structure_calls.truncate(c.structure_calls);
        self.place_root = c.place_root;
        self.cond_flow = c.cond_flow.take();
        // A check that stopped with "not implemented" may leave frames
        // open; the body is abandoned then, so only shrink.
        self.scopes.truncate(c.depths[0]);
        self.loops.truncate(c.depths[1]);
        self.subs.truncate(c.depths[2]);
        self.suspends.truncate(c.depths[3]);
        self.rets.truncate(c.depths[4]);
        #[cfg(debug_assertions)]
        if let Some(then) = &c.restored {
            self.assert_restored(then);
        }
        self.close_checkpoint(c);
    }

    /// Runs `f` and rolls everything it did back. `Ok(true)` when it
    /// reported an error: the trial failed.
    pub(crate) fn trial(
        &mut self,
        f: impl FnOnce(&mut Self) -> StageResult<()>,
    ) -> StageResult<bool> {
        self.trial_outcome(f).map(|o| o != Outcome::Fits)
    }

    /// [`Self::trial`], telling apart a trial whose every error is a
    /// limit (`trait-resolution-depth`, `item-too-complex`): a limit
    /// stops a proof or a body, so it says nothing about whether the
    /// code fits. Cost: one pass over the diagnostics the trial pushed.
    fn trial_outcome(
        &mut self,
        f: impl FnOnce(&mut Self) -> StageResult<()>,
    ) -> StageResult<Outcome> {
        #[cfg_attr(not(debug_assertions), expect(unused_mut))]
        let mut c = self.checkpoint();
        let depths = c.depths;
        let r = f(self);
        #[cfg(debug_assertions)]
        if r.is_err() {
            c.restored = None;
        }
        let (mut errors, mut limits) = (0, 0);
        for code in self.diags.error_codes_since(c.diags) {
            errors += 1;
            limits += usize::from(matches!(
                code,
                Code::TraitResolutionDepth | Code::ItemTooComplex
            ));
        }
        let outcome = match errors {
            0 => Outcome::Fits,
            _ if limits == errors => Outcome::Limited,
            _ => Outcome::Misfits,
        };
        debug_assert!(
            r.is_err() || self.depths() == depths,
            "a trial checks whole expressions, so its stacks balance"
        );
        self.rollback(c);
        r.map(|()| outcome)
    }

    // ------------------------------------------------------------ methods

    /// The instantiation choice (§2.5): the candidates of one trait for a
    /// receiver, in content order. One candidate is called directly.
    /// Otherwise the arguments that check alike for every candidate are
    /// inferred once, then each closure argument once
    /// (`trait.resolve.applies.closure`), each candidate is tried, and the
    /// one that fits is checked for real; several fits that differ only
    /// by an open literal default the literal and choose again
    /// (`trait.resolve.literal-arg`); several otherwise are
    /// `ambiguous-method`, none is `type-mismatch` listing them.
    pub(crate) fn choose_method(
        &mut self,
        (trait_, method, self_ty): (DefId, DefId, Ty),
        (cands, index): (&[Candidate], Option<&Instantiations>),
        recv: Option<Ref>,
        args: &Args<'_>,
        (n, bang): (NodeRef<'_>, bool),
        want: Option<Ty>,
    ) -> StageResult<(Ref, Ty)> {
        let target = (trait_, method, self_ty);
        if let [only] = cands {
            return self.call_candidate(target, only, recv, args, (n, bang), want);
        }
        let targs = std::mem::take(&mut self.method_targs);
        let pre = self.pre_args.len();
        let first_var = self.infer.var_count();
        self.precheck_args(args)?;
        let last_var = self.infer.var_count();
        let all =
            self.narrow_candidates((trait_, method), (cands, index), recv.is_some(), args, want);
        // One candidate left is called directly, as a lone candidate is:
        // a nested call under a known expected type tries no candidate.
        if let [only] = all.as_slice() {
            self.method_targs = targs;
            let r = self.call_candidate(target, &cands[*only], recv, args, (n, bang), want);
            self.pre_args.truncate(pre);
            return r;
        }
        // A closure is checked once, not per candidate; an error in it is
        // the call's one error, so no candidate list follows it.
        let closures = self.diags.mark();
        self.precheck_closures(target, recv.is_some(), args)?;
        let closure_failed = self.diags.errors_since(closures) > 0;
        let (mut fits, limited) =
            self.try_candidates(target, cands, &all, (recv, args, n, bang, want), &targs)?;
        if fits.len() > 1 {
            let pool = self.pool();
            let lits: Vec<(Ty, VarKind)> = self
                .infer
                .open_literals_since(pool, first_var)
                .into_iter()
                .filter(|(t, _)| {
                    matches!(pool.get(*t), TyData::Infer(v) if (v.raw() as usize) < last_var)
                })
                .collect();
            if !lits.is_empty() {
                for (t, k) in lits {
                    self.note_fallback(t, k);
                    let d = match k {
                        VarKind::SignedIntLit => Ty::I32,
                        VarKind::IntLit => Ty::prim(hd_types::Prim::Usize),
                        _ => Ty::prim(hd_types::Prim::F64),
                    };
                    let _ = self.infer.unify(pool, t, d);
                }
                (fits, _) =
                    self.try_candidates(target, cands, &fits, (recv, args, n, bang, want), &targs)?;
            }
        }
        // With no fit, a candidate that only met a limit is checked for
        // real, so the limit's error is the call's one error
        // (`trait.bound.depth.limit`), never "no instantiation fits".
        if fits.is_empty() {
            fits.extend(limited);
        }
        let r = match fits.as_slice() {
            [one] => {
                self.method_targs = targs;
                self.call_candidate(target, &cands[*one], recv, args, (n, bang), want)
            }
            _ if closure_failed => Ok((Ref(NONE), Ty::POISON)),
            [] => {
                let msg = format!(
                    "no instantiation of {} fits this call; it has {}",
                    self.cx.names.display_name(trait_),
                    self.instantiations_text(
                        trait_,
                        self_ty,
                        cands,
                        &(0..cands.len()).collect::<Vec<_>>()
                    )
                );
                self.err(Code::TypeMismatch, n, &msg);
                Ok((Ref(NONE), Ty::POISON))
            }
            several => {
                let msg = format!(
                    "{} fit this call: {}",
                    self.instantiations_text(trait_, self_ty, cands, several),
                    self.candidate_advice(
                        trait_,
                        method,
                        several.iter().map(|i| cands[*i].args),
                        n
                    )
                );
                self.err(Code::AmbiguousMethod, n, &msg);
                Ok((Ref(NONE), Ty::POISON))
            }
        };
        self.pre_args.truncate(pre);
        r
    }

    /// The candidates whose trial could fit (§2.5's fast reject, as
    /// rustc's `DeepRejectCtxt`): where the trait method's parameter or
    /// result is a trait parameter, the candidate's argument for it must
    /// have the head of the argument inferred before the trials, and of
    /// the expected result. Only rigid heads are compared, a primitive or
    /// a nominal type other than an optional: no coercion goes from one
    /// such head to another (`types.never.assignable`, the optional
    /// injection, trait values and unions all have other heads), so a
    /// candidate dropped here is one whose trial fails. With the
    /// candidates' `index`, a head of one of the first two trait arguments
    /// is one probe and the work is the candidates it leaves; without it,
    /// one step per candidate.
    fn narrow_candidates(
        &mut self,
        (trait_, method): (DefId, DefId),
        (cands, index): (&[Candidate], Option<&Instantiations>),
        has_recv: bool,
        args: &Args<'_>,
        want: Option<Ty>,
    ) -> Vec<usize> {
        let all = || (0..cands.len()).collect();
        let Some(sig) = self.declared_sig(method) else {
            return all();
        };
        let has_self = sig.receiver;
        let skip = usize::from(has_self && has_recv);
        let pool = self.pool();
        // The trait argument a declared type is, when it is one.
        let trait_arg = |t: Ty| match pool.get(t) {
            TyData::Param(p) if p.owner == trait_ && p.index > 0 => Some(usize::from(p.index) - 1),
            _ => None,
        };
        // (trait argument, the head its candidate value must have)
        let mut needs: Vec<(usize, RigidHead)> = Vec::new();
        let fixed = sig.params.len() - usize::from(sig.variadic);
        for (k, e) in args.positional.iter().enumerate() {
            let Some(&(_, ty)) = sig.params.get(k + skip).filter(|_| k + skip < fixed) else {
                break;
            };
            let got = (self.pre_args.iter().rev())
                .find(|p| p.0 == e.index())
                .map(|p| p.2);
            if let (Some(j), Some(h)) = (trait_arg(ty), got.and_then(|t| self.rigid_head(t))) {
                needs.push((j, h));
            }
        }
        if let (Some(j), Some(h)) = (
            trait_arg(sig.ret),
            want.filter(|w| *w != Ty::VOID)
                .and_then(|w| self.rigid_head(w)),
        ) {
            needs.push((j, h));
        }
        if needs.is_empty() {
            return all();
        }
        // The indexed needs, each one probe: the candidates with the head
        // and those with none, merged in candidate order, then intersected.
        let mut base: Option<Vec<usize>> = None;
        if let Some(index) = index {
            for &(j, h) in needs.iter().filter(|(j, _)| *j < 2) {
                let with = index.heads[j].get(&h.code()).map_or(&[][..], Vec::as_slice);
                let list = merged(with, &index.open[j]);
                crate::work::scan_work(1 + list.len());
                base = Some(match base {
                    None => list,
                    Some(b) => intersected(&b, &list),
                });
            }
        }
        let base = base.unwrap_or_else(all);
        crate::work::scan_work(base.len());
        base.into_iter()
            .filter(|&i| {
                let targs = pool.list_items(cands[i].args);
                needs.iter().all(|&(j, h)| {
                    targs
                        .get(j)
                        .and_then(|&t| self.rigid_head(t))
                        .is_none_or(|c| c == h)
                })
            })
            .collect()
    }

    /// The rigid head of `t` ([`Self::narrow_candidates`]): a primitive,
    /// or a nominal type other than an optional, once inference knows it.
    pub(crate) fn rigid_head(&self, t: Ty) -> Option<RigidHead> {
        let pool = self.pool();
        match pool.get(self.resolved(self.infer.resolve(pool, t))) {
            TyData::Prim(p) => Some(RigidHead::Prim(p)),
            TyData::Adt(AdtId::Declared(def), _) if def != self.cx.names.known.option => {
                Some(RigidHead::Adt(def))
            }
            _ => None,
        }
    }

    /// The candidates among `which` whose trial has no error, and the
    /// first whose every error is a limit ([`Outcome::Limited`]).
    fn try_candidates(
        &mut self,
        target: (DefId, DefId, Ty),
        cands: &[Candidate],
        which: &[usize],
        (recv, args, n, bang, want): (Option<Ref>, &Args<'_>, NodeRef<'_>, bool, Option<Ty>),
        targs: &[Ty],
    ) -> StageResult<(Vec<usize>, Option<usize>)> {
        let mut fits = Vec::new();
        let mut limited = None;
        for &i in which {
            crate::work::scan_work(1);
            let outcome = self.trial_outcome(|ck| {
                ck.method_targs = targs.to_vec();
                ck.call_candidate(target, &cands[i], recv, args, (n, bang), want)
                    .map(|_| ())
            })?;
            match outcome {
                Outcome::Fits => fits.push(i),
                Outcome::Limited => {
                    limited.get_or_insert(i);
                }
                Outcome::Misfits => {}
            }
        }
        Ok((fits, limited))
    }

    /// `Tr[A], Tr[B]` for the listed candidates, as the call sees them.
    fn instantiations_text(
        &self,
        trait_: DefId,
        self_ty: Ty,
        cands: &[Candidate],
        which: &[usize],
    ) -> String {
        let pool = self.pool();
        let shown: Vec<String> = which
            .iter()
            .map(|&i| {
                let t = pool.intern_ty(&TyData::TraitValue {
                    def: trait_,
                    args: cands[i].args,
                    bindings: vec![],
                });
                self.show(t)
            })
            .collect();
        format!("{}: {}", self.show(self_ty), shown.join(", "))
    }

    /// A waiting bound that one implementation alone can satisfy takes
    /// that implementation's head (`types.literal.local.obligation.single`):
    /// an open literal class, or the unknown parts of a known type, take
    /// the types the head gives them. None decides anything while several
    /// heads fit, or while the bound may also hold another way: by a
    /// clause of the environment the goal fits, a compiler-supplied or
    /// structural row, a template, or a type not yet known that may become
    /// a trait value. Whether it unified any type. Cost: one trial
    /// unification per clause of the trait and per head, stopping at the
    /// second head that fits.
    pub(crate) fn single_impl_fixes(&mut self, tref: TraitRef) -> bool {
        let pool = self.pool();
        let tr = tref.trait_;
        let self_ty = self.infer.resolve(pool, tref.self_ty);
        let args: Vec<Ty> = (pool.list_items(tref.args).iter())
            .map(|&a| self.infer.resolve(pool, a))
            .collect();
        let mut lits = Vec::new();
        self.open_literals(self_ty, &mut lits);
        for &a in &args {
            self.open_literals(a, &mut lits);
        }
        let bare = matches!(pool.get(self_ty), TyData::Infer(_));
        if lits.is_empty() && (bare || !pool.has_infer(self_ty)) {
            return false;
        }
        if bare && !lits.contains(&self.infer.shallow(pool, self_ty)) {
            return false;
        }
        let known = self.cx.names.known;
        let decls = self.cx.decls(&mut self.inline);
        let sealed = known.sealed();
        if sealed.answers_without_rows(tr)
            || tr == known.fn_trait
            || tr == known.fn_mut_trait
            || sealed.is_marker(&decls, pool, tr)
            || std::iter::once(self_ty)
                .chain(args.iter().copied())
                .any(|t| self.infer.may_hold(pool, t, hd_types::holds::PROJECTION))
        {
            return false;
        }
        // A clause of the environment that the goal fits may answer it.
        let clauses: Vec<(Ty, TyList)> = (0..self.env.clause_trait().len())
            .filter(|&i| self.env.clause_trait()[i] == tr)
            .map(|i| (self.env.clause_self()[i], self.env.clause_args()[i]))
            .collect();
        for (c, cargs) in clauses {
            let mark = self.infer.trial_mark();
            let fits = self.infer.unify(pool, c, self_ty).is_ok()
                && (pool.list_items(cargs).iter().zip(&args))
                    .all(|(&h, &a)| self.infer.unify(pool, h, a).is_ok());
            self.infer.rollback_trial(mark);
            if fits {
                return false;
            }
        }
        let view = self.cx.impls.hiding(self.unseen());
        let open = bare || args.iter().any(|&a| hd_types::lookup::open_arg(pool, a));
        let mut reads = hd_types::lookup::UniverseReads::default();
        let rows = Impls::Owned(&view).candidates(pool, tr, self_ty, &args, open, &mut reads);
        let signed: Vec<Ty> = (lits.iter().copied())
            .filter(|&l| self.infer.kind_of(pool, l) == Some(VarKind::SignedIntLit))
            .collect();
        let mut fit = None;
        for (at, t) in rows {
            let r = at.row as usize;
            if matches!(
                t.origin[r],
                ImplOrigin::TupleTemplate | ImplOrigin::UnionTemplate
            ) {
                return false;
            }
            let def = t.def[r];
            let vars: Vec<Ty> = (0..t.n_params[r])
                .map(|_| self.infer.fresh(pool, VarKind::General))
                .collect();
            let head = pool.subst_owner(t.head_self[r], def, &vars);
            let head_args: Vec<Ty> = (pool.list_items(t.head_args[r]).iter())
                .map(|&h| pool.subst_owner(h, def, &vars))
                .collect();
            if std::iter::once(head)
                .chain(head_args.iter().copied())
                .any(|t| self.infer.may_hold(pool, t, hd_types::holds::PROJECTION))
            {
                return false;
            }
            let mark = self.infer.trial_mark();
            let fits = self.infer.unify(pool, head, self_ty).is_ok()
                && head_args.len() == args.len()
                && (head_args.iter().zip(&args))
                    .all(|(&h, &a)| self.infer.unify(pool, h, a).is_ok())
                && signed.iter().all(|&l| {
                    let t = self.infer.resolve(pool, l);
                    !matches!(pool.get(t), TyData::Prim(p) if p.is_unsigned())
                });
            self.infer.rollback_trial(mark);
            if fits {
                if fit.is_some() {
                    return false;
                }
                fit = Some((head, head_args));
            }
        }
        let Some((head, head_args)) = fit else {
            return false;
        };
        let _ = self.infer.unify(pool, head, self_ty);
        for (h, a) in head_args.into_iter().zip(args) {
            let _ = self.infer.unify(pool, h, a);
        }
        true
    }

    /// One candidate's impl, a fresh variable for each impl parameter,
    /// and its residual bounds at those variables (§6.5's scheme).
    pub(crate) fn candidate_residual(
        &mut self,
        c: &Candidate,
        self_ty: Ty,
    ) -> StageResult<(DefId, Vec<Ty>, Vec<TraitRef>)> {
        let pool = self.pool();
        let row = c.row.row as usize;
        let table = candidate_table(self.cx.impl_table(c.row.module), row)?;
        let impl_def = table.def[row];
        let n_params = pool.list_items(c.impl_args).len();
        let vars: Vec<Ty> = (0..n_params)
            .map(|_| self.infer.fresh(pool, VarKind::General))
            .collect();
        let inst = |x: Ty| pool.subst_owner(x, impl_def, &vars);
        let impl_args: Vec<Ty> = pool
            .list_items(c.impl_args)
            .iter()
            .map(|x| inst(*x))
            .collect();
        // A tuple template's member steps number on after its bound
        // plan's, at the receiver's tuple type (`crates/hd_check/DESIGN.md` (trait solver) §3.9).
        let mut goals = plan_goals(pool, table, row, &impl_args);
        if matches!(
            table.origin[row],
            ImplOrigin::TupleTemplate | ImplOrigin::UnionTemplate
        ) && let Some(steps) = Impls::Owned(self.cx.impls).tuple_plan(impl_def)
        {
            let first = u16::try_from(table.plan[row].len()).unwrap_or(u16::MAX);
            let target = self.resolved(self_ty);
            goals.extend(positional_goals(pool, impl_def, &steps, target, first));
        }
        let residual: Vec<TraitRef> = goals
            .into_iter()
            .filter(|(i, _)| c.residual.contains(i))
            .map(|(_, g)| g)
            .collect();
        Ok((impl_def, vars, residual))
    }

    /// Whether candidate `c` of `self_ty` may apply: none of its residual
    /// bounds fails (`ref.read.auto.by-value` asks it before it takes a
    /// reference's own method). One goal per residual bound.
    pub(crate) fn candidate_may_apply(&mut self, c: &Candidate, self_ty: Ty) -> StageResult<bool> {
        let (_, _, residual) = self.candidate_residual(c, self_ty)?;
        for goal in residual {
            if matches!(self.solve(goal)?, hd_types::solver::Answer::Fails(_)) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Calls one candidate (§6.5's scheme): a fresh variable for each
    /// impl parameter the receiver left open, the arguments checked
    /// against its method, then, in a trial, the result against the
    /// expected type, then its residual bounds as obligations: one that
    /// fails is an error, one that still waits stays pending.
    pub(crate) fn call_candidate(
        &mut self,
        (trait_, method, self_ty): (DefId, DefId, Ty),
        c: &Candidate,
        recv: Option<Ref>,
        args: &Args<'_>,
        (n, bang): (NodeRef<'_>, bool),
        want: Option<Ty>,
    ) -> StageResult<(Ref, Ty)> {
        let pool = self.pool();
        let (impl_def, vars, residual) = self.candidate_residual(c, self_ty)?;
        let inst = |x: Ty| pool.subst_owner(x, impl_def, &vars);
        let targs: Vec<Ty> = pool.list_items(c.args).iter().map(|x| inst(*x)).collect();
        // A closed residual bound may already determine a trait argument
        // used by a method's own bounds, e.g. I: Iterator[T] for ByRef[I].
        // Learn those facts before checking collect's target bound; bounds
        // still waiting on call arguments are checked below as before.
        for &goal in &residual {
            if let hd_types::solver::Answer::Holds { learned, .. } = self.solve(goal)? {
                let _ = self.infer.unify_batch(pool, &learned);
            }
        }
        if let Some(value) = recv.filter(|_| !c.obligations.is_empty()) {
            let proof = c.obligations.subst(pool, impl_def, &vars);
            let source = crate::body::RegionSource::Value(value, self.b.ty_of(value));
            let tref = TraitRef {
                trait_,
                self_ty,
                args: pool.list(&targs),
            };
            self.region_uses.push((n.index(), source, tref, proof));
        }
        let (r, t) = self.trait_method_call(
            TraitTarget {
                trait_,
                method,
                self_ty,
                args: targs,
            },
            recv.map(|r| (r, (ChoiceKind::Impl, impl_def.raw()))),
            args,
            n,
            (bang, want),
        )?;
        // Trials need the expected result to reject candidates. Once a
        // winner is committed, the enclosing expression performs its own
        // coercion; reporting here too duplicates a failed conversion.
        if self.open_trials > 0
            && let Some(w) = want.filter(|w| *w != Ty::VOID)
        {
            self.coerce(r, t, w, n, "result", ExpectPosition::General);
        }
        // These residual obligations belong to this selected receiver impl,
        // not to arbitrary argument expressions. Preserve that explicit value
        // link if its producer's definite failure settles later.
        let pending_start = self.pending.len();
        for g in residual {
            // Fresh candidate parameters were not fixed by the receiver.
            // Their failures may belong to independent call arguments, so
            // retain unknown provenance rather than borrowing its cause.
            if let Some(value) = recv.filter(|_| c.n_fresh == 0) {
                self.require_reported_bound_noting(
                    g,
                    n,
                    Code::UnsatisfiedTraitBound,
                    crate::body::BoundReport {
                        root: self_ty,
                        kind: crate::body::BoundReportKind::ImplPrerequisite,
                        cause: self.report_origins.value(value),
                    },
                    value,
                )?;
            } else {
                self.require_ref(g, n)?;
            }
        }
        let pending_end = self.pending.len();
        self.link_pending_call(pending_start..pending_end, r, n.index());
        Ok((r, t))
    }

    /// Infers once, before the trials, every argument whose check does
    /// not need its expected type.
    fn precheck_args(&mut self, args: &Args<'_>) -> StageResult<()> {
        let all = args
            .positional
            .iter()
            .copied()
            .chain(args.spread)
            .chain(args.named.iter().map(|(_, e)| *e));
        for e in all {
            if needs_expected(e)
                || self.bound_local_ref(e)
                || self.pre_args.iter().any(|p| p.0 == e.index())
            {
                continue;
            }
            let (r, t) = self.expr(e, None)?;
            self.pre_args.push((e.index(), r, t));
        }
        Ok(())
    }

    /// Whether a closure argument checked against `want` would meet a
    /// parameter type still unknown: `want` is a variable, or a function
    /// type with an input that is one (§2.4 step 4).
    pub(crate) fn open_inputs(&self, want: Ty) -> bool {
        let pool = self.pool();
        let open = |t: Ty| matches!(pool.get(self.infer.shallow(pool, t)), TyData::Infer(_));
        match pool.get(self.resolved(self.infer.shallow(pool, want))) {
            TyData::Infer(_) => true,
            TyData::Fn { params, .. } => pool.list_items(params).iter().any(|&p| open(p)),
            _ => false,
        }
    }

    /// The type `want` takes once the arguments after a postponed closure
    /// are checked (§2.4 step 4): a trial checks each of `later` against
    /// its parameter type and rolls back, so the arguments are still
    /// checked and emitted in source order. For a function type, each
    /// input the trial solved with no variable left replaces its own, and
    /// the result stays, since the closure may solve it; for a variable,
    /// what the trial solved with no variable left. `None` when the trial
    /// reports an error, stops, or solves nothing. A later closure is not
    /// checked: it may need this one's types.
    pub(crate) fn solved_by_later(&mut self, want: Ty, later: &[(NodeRef<'_>, Ty)]) -> Option<Ty> {
        if later.is_empty() {
            return None;
        }
        let pool = self.pool();
        let before = pool.get(self.resolved(self.infer.shallow(pool, want)));
        let c = self.checkpoint();
        let mut checked = Ok(());
        for &(e, p) in later {
            if e.kind() == SyntaxKind::ClosureExpr {
                continue;
            }
            checked = self.normalize_deep(p).and_then(|w| {
                let (r, t) = self.arg_value(e, Some(w), false)?;
                self.coerce(r, t, w, e, "argument", ExpectPosition::General);
                Ok(())
            });
            if checked.is_err() {
                break;
            }
        }
        let solved = |t: Ty| !pool.has_infer(t) && !pool.has_poison(t);
        let got = match before {
            TyData::Fn {
                params,
                result,
                row,
                suspends,
                inputs,
                deps,
            } => {
                let old = pool.list_items(params).to_vec();
                let items: Vec<Ty> = old
                    .iter()
                    .map(|&p| {
                        Some(self.infer.resolve(pool, p))
                            .filter(|&t| solved(t))
                            .unwrap_or(p)
                    })
                    .collect();
                (items != old).then(|| {
                    pool.fn_ty(pool.list(&items), result, row)
                        .suspends(suspends)
                        .inputs(inputs)
                        .deps(deps)
                        .intern()
                })
            }
            _ => Some(self.infer.resolve(pool, want)).filter(|&t| solved(t)),
        };
        let got = got.filter(|_| checked.is_ok() && self.diags.errors_since(c.diags) == 0);
        self.rollback(c);
        got
    }

    /// An argument's value: the one inferred before the trials, or a
    /// check against `want` now.
    pub(crate) fn arg_value(
        &mut self,
        e: NodeRef<'_>,
        want: Option<Ty>,
        scoped_capture: bool,
    ) -> StageResult<(Ref, Ty)> {
        if let Some(&(_, r, t)) = self.pre_args.iter().rev().find(|p| p.0 == e.index()) {
            return Ok((r, t));
        }
        let saved = self.local_capture_argument;
        // A closure, or a bound method reference, written for a bare
        // `F < Fn(..)` parameter may capture local references
        // (`ref.generic.outlives.argument`).
        if scoped_capture {
            self.local_capture_argument = Some(e.index());
        }
        let result = self.expr(e, want);
        self.local_capture_argument = saved;
        result
    }

    // ------------------------------------------------------------ bounds

    /// Steps 7 and 8 of §2.4 for a call of `def`: each parameter named
    /// only in bounds is solved from the bounded parameter's
    /// instantiations of the bound's trait when every bound naming it
    /// allows exactly one and they agree (`types.generic.infer.bound`),
    /// repeated to a fixed point; then each parameter still unsolved
    /// takes its declared default (`types.generic.default.fill`). A
    /// parameter named only in bounds that stays unsolved waits for the
    /// end of the statement. Returns those parameters' indices: their
    /// bounds wait too.
    pub(crate) fn infer_through_bounds(
        &mut self,
        def: DefId,
        sig: &FnSig,
        vars: &[Ty],
        n: NodeRef<'_>,
    ) -> StageResult<Vec<usize>> {
        let pool = self.pool();
        let names = |t: Ty, i: usize| names_param(pool, t, def, i);
        let only: Vec<usize> = (0..sig.generics.len())
            .filter(|&i| {
                !sig.params.iter().any(|p| names(p.1, i))
                    && sig
                        .generics
                        .iter()
                        .enumerate()
                        .any(|(j, g)| j != i && g.bounds.iter().any(|b| names(*b, i)))
            })
            .collect();
        let mut several = vec![false; only.len()];
        let mut none = vec![false; only.len()];
        for _ in 0..=only.len() {
            let mut changed = false;
            for (k, &i) in only.iter().enumerate() {
                if !self.unsolved(vars[i]) {
                    continue;
                }
                match self.bound_instantiations(def, sig, vars, i)? {
                    BoundPick::Wait => {}
                    BoundPick::None => none[k] = true,
                    BoundPick::Several => several[k] = true,
                    BoundPick::One(pairs) => {
                        let snap = self.infer.snapshot();
                        let agree = pairs
                            .iter()
                            .all(|(a, b)| self.infer.unify(pool, *a, *b).is_ok());
                        if agree {
                            changed = true;
                        } else {
                            self.infer.rollback(snap);
                        }
                    }
                }
            }
            if !changed {
                break;
            }
        }
        for (i, g) in sig.generics.iter().enumerate() {
            if let Some(d) = g.default
                && self.unsolved(vars[i])
            {
                let d = pool.subst_owner(d, def, vars);
                let _ = self.infer.unify(pool, vars[i], d);
            }
        }
        // A bound with no instantiation is `unsatisfied-trait-bound`
        // (`types.generic.infer.bound.none`), checked with the others now.
        let mut open = Vec::new();
        for (k, &i) in only.iter().enumerate() {
            if self.unsolved(vars[i]) && !none[k] {
                self.open_params.push((vars[i], n.index(), several[k]));
                open.push(i);
            }
        }
        Ok(open)
    }

    /// `types.generic.default.fill` for a method call: a type parameter
    /// the arguments left unsolved takes its declared default, after the
    /// expected type had its say (`types.generic.default.argument-wins`).
    /// `inst` substitutes the impl's and the method's parameters.
    pub(crate) fn fill_method_defaults(
        &mut self,
        sig: &FnSig,
        vars: &[Ty],
        inst: &dyn Fn(Ty) -> Ty,
        want: Option<Ty>,
    ) -> StageResult<()> {
        let pool = self.pool();
        let open = |this: &Self| {
            sig.generics
                .iter()
                .enumerate()
                .any(|(i, g)| g.default.is_some() && this.unsolved(vars[i]))
        };
        // A bounded parameter the expected type can leave partly open,
        // as `List[_]` leaves `collect`'s target.
        let holes = |this: &Self| {
            sig.generics.iter().enumerate().any(|(i, g)| {
                !g.bounds.is_empty() && pool.has_infer(this.infer.resolve(pool, vars[i]))
            })
        };
        if !open(self) && !holes(self) {
            return Ok(());
        }
        if let Some(w) = want
            && w != Ty::VOID
            && !sig.suspends
        {
            let ret = self.normalize_deep(inst(sig.ret))?;
            let snap = self.infer.snapshot();
            if self.infer.unify(pool, ret, w).is_err() {
                self.infer.rollback(snap);
            }
        }
        self.fill_holes_from_bounds(sig, vars, inst)?;
        for (i, g) in sig.generics.iter().enumerate() {
            if let Some(d) = g.default
                && self.unsolved(vars[i])
            {
                let _ = self.infer.unify(pool, vars[i], inst(d));
            }
        }
        Ok(())
    }

    /// `types.generic.placeholder.local`: a type argument that is known
    /// but still holds inference holes, as `List[?]` from `List[_]`, takes
    /// them from each of its bounds whose trait it implements in exactly
    /// one way that fits, as a parameter named only in bounds does
    /// (`types.generic.infer.bound`).
    fn fill_holes_from_bounds(
        &mut self,
        sig: &FnSig,
        vars: &[Ty],
        inst: &dyn Fn(Ty) -> Ty,
    ) -> StageResult<()> {
        let pool = self.pool();
        for (j, g) in sig.generics.iter().enumerate() {
            let s = self.resolved(self.infer.resolve(pool, vars[j]));
            if matches!(pool.get(s), TyData::Infer(_)) || !pool.has_infer(s) {
                continue;
            }
            for b in &g.bounds {
                let b = self.infer.resolve(pool, inst(*b));
                let TyData::TraitValue { def: tr, args, .. } = pool.get(b) else {
                    continue;
                };
                let Some(found) = self.instantiation_args(s, tr)? else {
                    continue;
                };
                let want = pool.list_items(args).to_vec();
                let fit: Vec<Vec<Ty>> = found
                    .into_iter()
                    .filter(|got| self.can_unify_all(got, &want))
                    .collect();
                if let [one] = fit.as_slice() {
                    let snap = self.infer.snapshot();
                    if !one
                        .iter()
                        .zip(&want)
                        .all(|(a, b)| self.infer.unify(pool, *a, *b).is_ok())
                    {
                        self.infer.rollback(snap);
                    }
                }
            }
        }
        Ok(())
    }

    /// What the bounds naming parameter `i` allow: each bound's one
    /// instantiation, paired with the bound's own arguments to unify.
    fn bound_instantiations(
        &mut self,
        def: DefId,
        sig: &FnSig,
        vars: &[Ty],
        i: usize,
    ) -> StageResult<BoundPick> {
        let pool = self.pool();
        let mut pairs = Vec::new();
        let mut several = false;
        let mut none = false;
        for (j, g) in sig.generics.iter().enumerate() {
            for b in &g.bounds {
                if j == i || !names_param(pool, *b, def, i) {
                    continue;
                }
                let b = pool.subst_owner(*b, def, vars);
                let TyData::TraitValue { def: tr, args, .. } = pool.get(b) else {
                    continue;
                };
                let s = self.resolved(self.infer.shallow(pool, vars[j]));
                if matches!(pool.get(s), TyData::Infer(_)) {
                    return Ok(BoundPick::Wait);
                }
                let s = self.infer.resolve(pool, s);
                let Some(found) = self.instantiation_args(s, tr)? else {
                    return Ok(BoundPick::Wait);
                };
                let want = pool.list_items(args).to_vec();
                let fit: Vec<Vec<Ty>> = found
                    .into_iter()
                    .filter(|got| self.can_unify_all(got, &want))
                    .collect();
                match fit.as_slice() {
                    [] => none = true,
                    [one] => pairs.extend(one.iter().copied().zip(want.iter().copied())),
                    _ => several = true,
                }
            }
        }
        Ok(if none {
            BoundPick::None
        } else if several {
            BoundPick::Several
        } else {
            BoundPick::One(pairs)
        })
    }

    /// The instantiations of `tr` that `s` implements, as trait argument
    /// lists over fresh variables: a parameter's clauses, a trait value's
    /// own arguments, or the `Instantiations` goal's candidates. `None`
    /// when the answer waits for inference.
    fn instantiation_args(&mut self, s: Ty, tr: DefId) -> StageResult<Option<Vec<Vec<Ty>>>> {
        let pool = self.pool();
        if (tr == self.cx.names.known.fn_trait || tr == self.cx.names.known.fn_mut_trait)
            && let Some(args) = self.fn_trait_args_of(s)
        {
            return Ok(Some(vec![args.to_vec()]));
        }
        match pool.get(s) {
            // An opaque result answers by its declared bound, a clause on
            // it as on a parameter (`add_opaque_bounds`), never by the
            // impls of its hidden type.
            TyData::Param(_) | TyData::Opaque { .. } => {
                self.add_opaque_bounds(s);
                return Ok(Some(
                    self.env
                        .clauses_of(s)
                        .iter()
                        .map(|&c| c as usize)
                        .filter(|&c| self.env.clause_trait()[c] == tr)
                        .map(|c| pool.list_items(self.env.clause_args()[c]).to_vec())
                        .collect(),
                ));
            }
            TyData::TraitValue { def, args, .. } => {
                return Ok(Some(if def == tr {
                    vec![pool.list_items(args).to_vec()]
                } else {
                    vec![]
                }));
            }
            TyData::Poison | TyData::Never => return Ok(None),
            // The solver answers the rest below.
            TyData::Prim(_)
            | TyData::Adt(..)
            | TyData::Ref { .. }
            | TyData::Fn { .. }
            | TyData::Closure { .. }
            | TyData::Assoc { .. }
            | TyData::Const(_)
            | TyData::Infer(_)
            | TyData::Canon(_)
            | TyData::Row(_)
            | TyData::Context(_) => {}
        }
        let goal = Goal::Instantiations {
            self_ty: s,
            trait_: tr,
        };
        match self.solve_goal(&goal)? {
            Answer::Candidates(cands) => {
                let mut out = Vec::with_capacity(cands.len());
                for c in cands {
                    let Some(table) = self.cx.impl_table(c.row.module) else {
                        continue;
                    };
                    let impl_def = table.def[c.row.row as usize];
                    let vars: Vec<Ty> = (0..pool.list_items(c.impl_args).len())
                        .map(|_| self.infer.fresh(pool, VarKind::General))
                        .collect();
                    out.push(
                        pool.list_items(c.args)
                            .iter()
                            .map(|x| pool.subst_owner(*x, impl_def, &vars))
                            .collect(),
                    );
                }
                Ok(Some(out))
            }
            Answer::Fails(_) => Ok(Some(vec![])),
            _ => Ok(None),
        }
    }

    fn can_unify_all(&mut self, a: &[Ty], b: &[Ty]) -> bool {
        let pool = self.pool();
        let snap = self.infer.snapshot();
        let ok = a.len() == b.len()
            && a.iter()
                .zip(b)
                .all(|(x, y)| self.infer.unify(pool, *x, *y).is_ok());
        self.infer.rollback(snap);
        ok
    }

    /// An unbound variable that no literal joined.
    pub(crate) fn unsolved(&self, t: Ty) -> bool {
        let pool = self.pool();
        matches!(pool.get(self.infer.shallow(pool, t)), TyData::Infer(_))
            && self.infer.kind_of(pool, t) == Some(VarKind::General)
    }

    /// Step 9 of §2.4 for the parameters recorded since `start`: one
    /// still unsolved is `ambiguous-type` when a bound allowed several
    /// instantiations (`types.generic.infer.bound.no-default.ambiguous`),
    /// else `cannot-infer-type`. It then stands for poison, so its
    /// waiting bounds add nothing.
    pub(crate) fn close_open_params(&mut self, start: usize) {
        if self.open_params.len() <= start {
            return;
        }
        let pool = self.pool();
        for (v, at, several) in self.open_params.split_off(start) {
            if !self.unsolved(v) {
                continue;
            }
            let node = self.cx.src.parse.tree.node(at);
            if several {
                self.err(
                    Code::AmbiguousType,
                    node,
                    "a type argument has several instantiations through its bound; write it explicitly",
                );
            } else {
                self.err(
                    Code::CannotInferType,
                    node,
                    "a type argument named only in bounds has no solution; write it explicitly",
                );
            }
            self.infer
                .rebind(pool, self.infer.shallow(pool, v), Ty::POISON);
        }
    }
}

/// What the bounds naming one parameter allow.
/// How a trial ended ([`Ck::trial_outcome`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Outcome {
    /// No error.
    Fits,
    /// Errors, each a limit.
    Limited,
    /// An error that is not a limit.
    Misfits,
}

/// A head no coercion leaves ([`Ck::narrow_candidates`]).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RigidHead {
    Prim(hd_types::Prim),
    Adt(DefId),
}

impl RigidHead {
    /// The head as an index key ([`Instantiations`]): a primitive's
    /// number with the top bit set, or a type's definition.
    pub(crate) fn code(self) -> u64 {
        match self {
            RigidHead::Prim(p) => (1 << 63) | p as u64,
            RigidHead::Adt(d) => u64::from(d.raw()),
        }
    }
}

/// The candidate numbers of two ascending lists, ascending.
fn merged(a: &[u32], b: &[u32]) -> Vec<usize> {
    let (mut i, mut k) = (0, 0);
    let mut out = Vec::with_capacity(a.len() + b.len());
    while i < a.len() || k < b.len() {
        if k == b.len() || (i < a.len() && a[i] < b[k]) {
            out.push(a[i] as usize);
            i += 1;
        } else {
            out.push(b[k] as usize);
            k += 1;
        }
    }
    out
}

/// The numbers in both ascending lists.
fn intersected(a: &[usize], b: &[usize]) -> Vec<usize> {
    let (mut i, mut k) = (0, 0);
    let mut out = Vec::new();
    while i < a.len() && k < b.len() {
        match a[i].cmp(&b[k]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => k += 1,
            std::cmp::Ordering::Equal => {
                out.push(a[i]);
                i += 1;
                k += 1;
            }
        }
    }
    out
}

enum BoundPick {
    /// A bounded parameter is not known yet.
    Wait,
    /// Some bound allows no instantiation: the bound check reports it.
    None,
    /// Some bound allows several.
    Several,
    /// Each bound allows one: pairs to unify.
    One(Vec<(Ty, Ty)>),
}

/// Whether `t` names parameter `i` of `owner`.
pub(crate) fn names_param(pool: hd_types::Types<'_>, t: Ty, owner: DefId, i: usize) -> bool {
    let hit = std::cell::Cell::new(false);
    let _ = pool.subst(t, &|p: ParamRef| {
        if p.owner == owner && p.index as usize == i {
            hit.set(true);
        }
        None
    });
    hit.get()
}

/// Whether an argument's check depends on its expected type, so
/// [`Ck::precheck_args`] leaves it out (§2.4 step 4): a closure, checked
/// once by `precheck_closures`, and a contextual variant, an empty
/// collection, a branch, or a composite holding one, which a trial checks
/// once per candidate.
fn needs_expected(e: NodeRef<'_>) -> bool {
    match e.kind() {
        SyntaxKind::ClosureExpr
        | SyntaxKind::VariantExpr
        | SyntaxKind::IfExpr
        | SyntaxKind::MatchExpr
        | SyntaxKind::Block => true,
        SyntaxKind::CallExpr => e
            .children()
            .next()
            .is_some_and(|c| c.kind() == SyntaxKind::VariantExpr),
        SyntaxKind::ListExpr | SyntaxKind::MapExpr => {
            e.children().next().is_none() || e.children().any(needs_expected)
        }
        SyntaxKind::TupleExpr | SyntaxKind::ParenExpr => e.children().any(needs_expected),
        _ => false,
    }
}

/// The candidate row's declaration, bound plan and origin must all exist.
pub fn candidate_table(table: Option<&ImplTable>, row: usize) -> StageResult<&ImplTable> {
    let table = table.ok_or_else(|| invalid_candidate_metadata("registered impl table"))?;
    if row < table.def.len() && row < table.plan.len() && row < table.origin.len() {
        Ok(table)
    } else {
        Err(invalid_candidate_metadata("complete impl row"))
    }
}

#[cold]
fn invalid_candidate_metadata(needed: &str) -> NotImplemented {
    NotImplemented::bug(Stage::Body, format!("solver candidate requires {needed}"))
}
