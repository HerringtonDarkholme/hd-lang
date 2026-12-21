//! The body state a speculation may change, and its one undo log (#3298,
//! `crates/hd_check/DESIGN.md` (type checking) §3.5). rustc's
//! `InferCtxtUndoLogs` over `ena`'s snapshot vectors is the model: every
//! field is private and read through [`std::ops::Deref`]; every write goes
//! through a setter that logs its inverse while a speculation is open, so
//! a rollback undoes exactly what the speculation wrote, newest first.
//!
//! One table below names each field once with its kind, and the setters,
//! the undo variants and their reversal are generated from it:
//! - `vec`: a column, whose pushes, pops and element writes log their
//!   inverse;
//! - `locals`: a [`LocalSet`], a column of locals with a membership index,
//!   which is only pushed;
//! - `set` and `map`: an insert or a remove logs the key, or the old value;
//! - `cell`: a value whose old value is logged when it is set;
//! - `marked`: a part with its own exact rollback to a mark, whose marks
//!   [`Speculative::open`] records.
//!
//! The TIR builder, the inference table and the diagnostics keep their own
//! storage and rollback; [`crate::trial`] records their marks next to this
//! log's. Cost: one log entry per write made inside a speculation, none
//! outside one, and a rollback linear in the entries it undoes.

use std::ops::Deref;

use hd_base::{DefId, HashMap, HashSet, LocalId, NodeIdx, Span};
use hd_tir::ir::Ref;
use hd_types::Ty;
use hd_types::solver::ParamEnv;

use crate::body::{
    FailedBoundKey, GuardView, LetMutKind, LocalSet, MatchGuard, NodeRefIdx, RegionUse,
};

/// The inverse of a change to a column.
pub(crate) enum VecUndo<T> {
    /// An element was pushed.
    Push,
    /// This element was popped.
    Pop(T),
    /// The element at this index held this value.
    Set(usize, T),
    /// The column was replaced; this was it.
    Replace(Vec<T>),
}

/// The inverse of a change to a set.
pub(crate) enum SetUndo<K> {
    /// This key was inserted.
    Insert(K),
    /// This key was removed.
    Remove(K),
    /// The set was replaced; this was it.
    Replace(HashSet<K>),
}

/// The inverse of a change to a map: what the key held.
pub(crate) struct MapUndo<K, V>(K, Option<V>);

/// The value a cell held before it was set.
pub(crate) struct CellUndo<T>(T);

/// A change to state outside [`Speculative`] that its log undoes, given
/// that state at the rollback.
pub(crate) enum Outer {
    /// A local's flags before bits were set in them.
    Flags(LocalId, u16),
    /// A key pushed to the used keys of the row frame at this index.
    RowKey(usize),
    /// A row parameter pushed to the used row of the frame at this index.
    RowParam(usize),
    /// An edge pushed to the inferred row frame at this index.
    RowEdge(usize),
}

/// Which of the init fact sets a fact went to.
#[derive(Clone, Copy)]
pub(crate) enum Fact {
    Read,
    Call,
    Dispatch,
    Write,
}

/// A part with its own exact rollback to a mark.
pub(crate) trait Marked {
    type Mark;
    fn mark(&self) -> Self::Mark;
    fn rollback(&mut self, mark: Self::Mark);
    /// The outermost speculation closed: nothing can roll back.
    fn committed(&mut self) {}
}

impl Marked for ParamEnv {
    type Mark = usize;
    fn mark(&self) -> usize {
        self.len()
    }
    fn rollback(&mut self, mark: usize) {
        self.truncate(mark);
    }
}

impl Marked for crate::join::Joins {
    type Mark = usize;
    fn mark(&self) -> usize {
        Self::mark(self)
    }
    fn rollback(&mut self, mark: usize) {
        Self::rollback(self, mark);
    }
}

impl Marked for crate::reported_bounds::Reported<FailedBoundKey> {
    type Mark = usize;
    fn mark(&self) -> usize {
        Self::mark(self)
    }
    fn rollback(&mut self, mark: usize) {
        Self::rollback(self, mark);
    }
}

impl Marked for crate::report_origins::Origins {
    type Mark = usize;
    fn mark(&self) -> usize {
        Self::mark(self)
    }
    fn rollback(&mut self, mark: usize) {
        Self::rollback(self, mark);
    }
    fn committed(&mut self) {
        Self::committed(self);
    }
}

impl Marked for crate::comparison::SourceFacts {
    type Mark = crate::comparison::FactsMark;
    fn mark(&self) -> Self::Mark {
        Self::mark(self)
    }
    fn rollback(&mut self, mark: Self::Mark) {
        self.truncate(mark);
    }
}

/// A local function group's rows: the phase it is in rolls back to its
/// mark. A speculation inside a group leaves the group in its phase.
impl Marked for Option<crate::local_rows::LocalRows> {
    type Mark = Option<crate::local_rows::Mark>;
    fn mark(&self) -> Self::Mark {
        self.as_ref().map(crate::local_rows::LocalRows::mark)
    }
    fn rollback(&mut self, mark: Self::Mark) {
        if let (Some(rows), Some(mark)) = (self, mark) {
            rows.rollback(mark);
        }
    }
}

/// A writer of one field: the field, and the log while a speculation is
/// open.
pub(crate) struct Logged<'a, T, U> {
    v: &'a mut T,
    log: Option<&'a mut Vec<Undo>>,
    wrap: fn(U) -> Undo,
}

impl<T, U> Logged<'_, T, U> {
    fn note(&mut self, u: impl FnOnce(&T) -> U) {
        if let Some(log) = &mut self.log {
            log.push((self.wrap)(u(self.v)));
        }
    }

    fn logging(&self) -> bool {
        self.log.is_some()
    }
}

impl<'a, T: Clone> Logged<'a, Vec<T>, VecUndo<T>> {
    pub(crate) fn push(&mut self, x: T) {
        self.v.push(x);
        self.note(|_| VecUndo::Push);
    }

    pub(crate) fn pop(&mut self) -> Option<T> {
        let x = self.v.pop()?;
        if self.logging() {
            let kept = x.clone();
            self.note(|_| VecUndo::Pop(kept));
        }
        Some(x)
    }

    /// Drops the elements from `len` on.
    pub(crate) fn truncate(&mut self, len: usize) {
        while self.v.len() > len {
            let Some(x) = self.v.pop() else { break };
            self.note(|_| VecUndo::Pop(x));
        }
    }

    /// The element at `i`, to change in place; its old value is logged.
    pub(crate) fn at(mut self, i: usize) -> Option<&'a mut T> {
        if self.logging() {
            let old = self.v.get(i)?.clone();
            self.note(|_| VecUndo::Set(i, old));
        }
        self.v.get_mut(i)
    }

    /// Replaces the column and returns the old one.
    pub(crate) fn replace(&mut self, new: Vec<T>) -> Vec<T> {
        if self.logging() {
            self.note(|v| VecUndo::Replace(v.clone()));
        }
        std::mem::replace(self.v, new)
    }

    pub(crate) fn take(&mut self) -> Vec<T> {
        self.replace(Vec::new())
    }

    pub(crate) fn retain(&mut self, f: impl FnMut(&T) -> bool) {
        if self.logging() {
            self.note(|v| VecUndo::Replace(v.clone()));
        }
        self.v.retain(f);
    }

    /// Stable extraction from a suffix. In a trial only this suffix
    /// can change. Log the original slots in reverse pop order.
    pub(crate) fn extract_into(
        &mut self,
        start: usize,
        batch: &mut Vec<T>,
        take: impl Fn(&T) -> bool,
    ) {
        if start >= self.v.len() {
            return;
        }
        if !self.logging() {
            batch.extend(self.v.extract_if(start.., |item| take(item)));
            return;
        }
        let Some(first) = self.v[start..].iter().position(&take) else {
            return;
        };
        for (index, item) in self.split_off(start + first).into_iter().enumerate() {
            if index == 0 || take(&item) {
                batch.push(item);
            } else {
                self.push(item);
            }
        }
    }

    /// Removes and returns the elements from `at` on.
    pub(crate) fn split_off(&mut self, at: usize) -> Vec<T> {
        let tail = self.v.split_off(at.min(self.v.len()));
        for x in tail.iter().rev() {
            if self.logging() {
                let x = x.clone();
                self.note(|_| VecUndo::Pop(x));
            }
        }
        tail
    }
}

impl Logged<'_, LocalSet, VecUndo<LocalId>> {
    pub(crate) fn push(&mut self, l: LocalId) {
        if !self.v.contains(l) {
            self.v.push(l);
            self.note(|_| VecUndo::Push);
        }
    }
}

impl<K: Clone + Eq + std::hash::Hash> Logged<'_, HashSet<K>, SetUndo<K>> {
    pub(crate) fn insert(&mut self, k: K) -> bool {
        let new = self.v.insert(k.clone());
        if new {
            self.note(|_| SetUndo::Insert(k));
        }
        new
    }

    pub(crate) fn remove(&mut self, k: &K) -> bool {
        let was = self.v.remove(k);
        if was {
            self.note(|_| SetUndo::Remove(k.clone()));
        }
        was
    }

    /// Replaces the set and returns the old one.
    pub(crate) fn replace(&mut self, new: HashSet<K>) -> HashSet<K> {
        if self.logging() {
            self.note(|v| SetUndo::Replace(v.clone()));
        }
        std::mem::replace(self.v, new)
    }
}

impl<'a, K: Clone + Eq + std::hash::Hash, V: Clone> Logged<'a, HashMap<K, V>, MapUndo<K, V>> {
    pub(crate) fn insert(&mut self, k: K, v: V) -> Option<V> {
        let old = self.v.insert(k.clone(), v);
        if self.logging() {
            let was = old.clone();
            self.note(|_| MapUndo(k, was));
        }
        old
    }

    /// The value at `k`, to change in place; its old value is logged.
    pub(crate) fn at(mut self, k: &K) -> Option<&'a mut V> {
        if self.logging() {
            let old = self.v.get(k)?.clone();
            self.note(|_| MapUndo(k.clone(), Some(old)));
        }
        self.v.get_mut(k)
    }
}

impl<'a, T: Clone> Logged<'a, T, CellUndo<T>> {
    /// Sets the value and returns the old one.
    pub(crate) fn set(&mut self, x: T) -> T {
        if self.logging() {
            self.note(|v| CellUndo(v.clone()));
        }
        std::mem::replace(self.v, x)
    }

    /// The value, to change in place; its old value is logged.
    pub(crate) fn at(mut self) -> &'a mut T {
        if self.logging() {
            self.note(|v| CellUndo(v.clone()));
        }
        self.v
    }
}

impl<T: Default + Clone> Logged<'_, T, CellUndo<T>> {
    pub(crate) fn take(&mut self) -> T {
        self.set(T::default())
    }
}

trait Reverse<T> {
    fn reverse(self, on: &mut T);
}

impl<T> Reverse<Vec<T>> for VecUndo<T> {
    fn reverse(self, on: &mut Vec<T>) {
        match self {
            Self::Push => {
                on.pop();
            }
            Self::Pop(x) => on.push(x),
            Self::Set(i, x) => {
                if let Some(slot) = on.get_mut(i) {
                    *slot = x;
                }
            }
            Self::Replace(v) => *on = v,
        }
    }
}

impl Reverse<LocalSet> for VecUndo<LocalId> {
    fn reverse(self, on: &mut LocalSet) {
        match self {
            Self::Push => on.truncate(on.len().saturating_sub(1)),
            Self::Pop(_) | Self::Set(..) | Self::Replace(_) => {
                debug_assert!(false, "a local set is only pushed");
            }
        }
    }
}

impl<K: Eq + std::hash::Hash> Reverse<HashSet<K>> for SetUndo<K> {
    fn reverse(self, on: &mut HashSet<K>) {
        match self {
            Self::Insert(k) => {
                on.remove(&k);
            }
            Self::Remove(k) => {
                on.insert(k);
            }
            Self::Replace(s) => *on = s,
        }
    }
}

impl<K: Eq + std::hash::Hash, V> Reverse<HashMap<K, V>> for MapUndo<K, V> {
    fn reverse(self, on: &mut HashMap<K, V>) {
        match self {
            Self(k, Some(v)) => {
                on.insert(k, v);
            }
            Self(k, None) => {
                on.remove(&k);
            }
        }
    }
}

impl<T> Reverse<T> for CellUndo<T> {
    fn reverse(self, on: &mut T) {
        *on = self.0;
    }
}

macro_rules! speculative {
    (
        vec { $($vf:ident / $vw:ident: $vt:ty,)* }
        locals { $($lf:ident / $lw:ident,)* }
        set { $($sf:ident / $sw:ident: $st:ty,)* }
        map { $($mf:ident / $mw:ident: $mk:ty => $mv:ty,)* }
        cell { $($cf:ident / $cw:ident: $ct:ty,)* }
        marked { $($kf:ident / $kw:ident: $kt:ty,)* }
    ) => {
        /// The fields, read through [`Speculative`].
        pub(crate) struct Values {
            $(pub(crate) $vf: Vec<$vt>,)*
            $(pub(crate) $lf: LocalSet,)*
            $(pub(crate) $sf: HashSet<$st>,)*
            $(pub(crate) $mf: HashMap<$mk, $mv>,)*
            $(pub(crate) $cf: $ct,)*
            $(pub(crate) $kf: $kt,)*
            /// What the body reads, calls and writes at module
            /// initialization.
            pub(crate) facts: crate::init::InitFacts,
        }

        /// One logged change, named by its field.
        #[allow(non_camel_case_types)]
        pub(crate) enum Undo {
            $($vf(VecUndo<$vt>),)*
            $($lf(VecUndo<LocalId>),)*
            $($sf(SetUndo<$st>),)*
            $($mf(MapUndo<$mk, $mv>),)*
            $($cf(CellUndo<$ct>),)*
            Fact(Fact, DefId),
            RowBank(usize, crate::rows::RowOrigin),
            Outer(Outer),
        }

        /// The marks of the marked parts.
        struct Marks {
            $($kf: <$kt as Marked>::Mark,)*
        }

        impl Speculative {
            $(
                pub(crate) fn $vw(&mut self) -> Logged<'_, Vec<$vt>, VecUndo<$vt>> {
                    let log = (self.open > 0).then_some(&mut self.log);
                    Logged { v: &mut self.v.$vf, log, wrap: Undo::$vf }
                }
            )*
            $(
                pub(crate) fn $lw(&mut self) -> Logged<'_, LocalSet, VecUndo<LocalId>> {
                    let log = (self.open > 0).then_some(&mut self.log);
                    Logged { v: &mut self.v.$lf, log, wrap: Undo::$lf }
                }
            )*
            $(
                pub(crate) fn $sw(&mut self) -> Logged<'_, HashSet<$st>, SetUndo<$st>> {
                    let log = (self.open > 0).then_some(&mut self.log);
                    Logged { v: &mut self.v.$sf, log, wrap: Undo::$sf }
                }
            )*
            $(
                pub(crate) fn $mw(&mut self) -> Logged<'_, HashMap<$mk, $mv>, MapUndo<$mk, $mv>> {
                    let log = (self.open > 0).then_some(&mut self.log);
                    Logged { v: &mut self.v.$mf, log, wrap: Undo::$mf }
                }
            )*
            $(
                pub(crate) fn $cw(&mut self) -> Logged<'_, $ct, CellUndo<$ct>> {
                    let log = (self.open > 0).then_some(&mut self.log);
                    Logged { v: &mut self.v.$cf, log, wrap: Undo::$cf }
                }
            )*
            $(
                /// The part, which rolls back by its own mark.
                pub(crate) fn $kw(&mut self) -> &mut $kt {
                    &mut self.v.$kf
                }
            )*

            fn marks(&self) -> Marks {
                Marks { $($kf: Marked::mark(&self.v.$kf),)* }
            }

            fn rollback_marks(&mut self, m: Marks) {
                $(Marked::rollback(&mut self.v.$kf, m.$kf);)*
            }

            fn committed(&mut self) {
                $(Marked::committed(&mut self.v.$kf);)*
            }

            fn reverse(&mut self, u: Undo, outer: &mut impl FnMut(Outer)) {
                match u {
                    $(Undo::$vf(u) => u.reverse(&mut self.v.$vf),)*
                    $(Undo::$lf(u) => u.reverse(&mut self.v.$lf),)*
                    $(Undo::$sf(u) => u.reverse(&mut self.v.$sf),)*
                    $(Undo::$mf(u) => u.reverse(&mut self.v.$mf),)*
                    $(Undo::$cf(u) => u.reverse(&mut self.v.$cf),)*
                    Undo::Fact(which, d) => {
                        self.fact_set(which).remove(&d);
                    }
                    Undo::RowBank(i, origin) => {
                        if let Some(bank) = self.v.row_banks.get_mut(i) {
                            bank.remove(&origin);
                        }
                    }
                    Undo::Outer(o) => outer(o),
                }
            }
        }
    };
}

speculative! {
    vec {
        comparison_tys / comparison_tys_mut: (Ty, Ty),
        strict_rets / strict_rets_mut: Ty,
        opaque_rets / opaque_rets_mut: (Ty, Ty, Ty),
        recursive_returns / recursive_returns_mut: Ty,
        changed_locals / changed_locals_mut: LocalId,
        mut_params / mut_params_mut: (LocalId, NodeIdx),
        mut_bindings / mut_bindings_mut: (LocalId, NodeIdx, Option<LetMutKind>),
        deferred / deferred_mut: crate::body::Deferred,
        region_uses / region_uses_mut: RegionUse,
        marker_uses / marker_uses_mut: (RegionUse, String),
        bound / bound_mut: (LocalId, usize),
        lit_nodes / lit_nodes_mut: (Ref, NodeIdx, bool),
        overflow_lits / overflow_lits_mut: Ref,
        neg_nodes / neg_nodes_mut: (Ty, NodeIdx),
        global_values / global_values_mut: Ref,
        local_ref_call_targs / local_ref_call_targs_mut: (NodeIdx, Vec<Ty>, usize),
        row_banks / row_banks_mut: HashMap<crate::rows::RowOrigin, Ty>,
        row_sources / row_sources_mut: (Ty, crate::rows::RowOrigin),
        crossing_closures / crossing_closures_mut: (u32, DefId),
        guard_bindings / guard_bindings_mut: GuardView,
        match_guards / match_guards_mut: MatchGuard,
        user_locals / user_locals_mut: (LocalId, NodeIdx),
        absorbed / absorbed_mut: Span,
        pre_args / pre_args_mut: (NodeRefIdx, Ref, Ty),
        structure_calls / structure_calls_mut: (DefId, Ty),
    }
    locals {
        using_locals / using_locals_mut,
        mut_locals / mut_locals_mut,
        ref_taken / ref_taken_mut,
    }
    set {
        fell_back / fell_back_mut: u32,
        uninit / uninit_mut: LocalId,
        ref_captured / ref_captured_mut: LocalId,
        scoped_closures / scoped_closures_mut: NodeIdx,
        bound_escapes / bound_escapes_mut: u32,
        boxes / boxes_mut: u32,
        declared_tys / declared_tys_mut: Ty,
        crossing_uses / crossing_uses_mut: NodeIdx,
        norm_reported / norm_reported_mut: Ty,
        depth_at / depth_at_mut: (u32, u32),
    }
    map {
        named_fns / named_fns_mut: (u32, u32) => DefId,
        written_targs / written_targs_mut: Ty => (NodeIdx, NodeIdx),
        local_forms / local_forms_mut: LocalId => crate::local::LocalForm,
        ref_origins / ref_origins_mut: LocalId => hd_base::TokenIdx,
        closure_writes / closure_writes_mut: NodeIdx => LocalId,
        local_inits / local_inits_mut: LocalId => NodeIdx,
        fn_bounds / fn_bounds_mut: Ty => Ty,
        ref_bound / ref_bound_mut: LocalId => bool,
        local_generics / local_generics_mut: LocalId => crate::local::LocalGeneric,
    }
    cell {
        receiver_cause_used / receiver_cause_used_mut: bool,
        annotation_payload / annotation_payload_mut: Option<NodeIdx>,
        initializer_type / initializer_type_mut: Option<NodeIdx>,
        stmt_binding / stmt_binding_mut: Option<NodeIdx>,
        cond_flow / cond_flow_mut: Option<crate::init::CondFlow>,
        place_root / place_root_mut: Option<(NodeIdx, (Ref, Ty))>,
        read_poison_name / read_poison_name_mut: bool,
        next_gen / next_gen_mut: u16,
    }
    marked {
        env / env_mut: ParamEnv,
        joins / joins_mut: crate::join::Joins,
        reported_bounds / reported_bounds_mut: crate::reported_bounds::Reported<FailedBoundKey>,
        report_origins / report_origins_raw: crate::report_origins::Origins,
        tool_facts / tool_facts_mut: crate::comparison::SourceFacts,
        local_rows / local_rows_mut: Option<crate::local_rows::LocalRows>,
    }
}

/// The body state a speculation may change, with its undo log.
pub(crate) struct Speculative {
    v: Values,
    log: Vec<Undo>,
    /// The speculations open: the log records while one is.
    open: u32,
    /// The open speculations that are full checks ([`crate::trial`]).
    trials: u32,
}

/// A speculation's start: the log length and the marked parts' marks.
pub(crate) struct Mark {
    log: usize,
    marks: Marks,
}

impl Deref for Speculative {
    type Target = Values;
    fn deref(&self) -> &Values {
        &self.v
    }
}

impl Speculative {
    pub(crate) fn new(v: Values) -> Self {
        Self {
            v,
            log: Vec::new(),
            open: 0,
            trials: 0,
        }
    }

    /// Whether a full check is being tried (a candidate's trial): what it
    /// reports is only counted, never shown.
    pub(crate) fn in_trial(&self) -> bool {
        self.trials > 0
    }

    /// The construction causes, which log their changes while a
    /// speculation is open.
    pub(crate) fn origins(&mut self) -> OriginsLog<'_> {
        let logging = self.open > 0;
        OriginsLog {
            logging,
            o: self.report_origins_raw(),
        }
    }

    /// Opens a speculation; `trial` when it is a full check.
    pub(crate) fn open(&mut self, trial: bool) -> Mark {
        self.open += 1;
        self.trials += u32::from(trial);
        Mark {
            log: self.log.len(),
            marks: self.marks(),
        }
    }

    /// Closes a speculation and keeps what it did: an enclosing one may
    /// still roll it back.
    pub(crate) fn keep(&mut self, _: Mark, trial: bool) {
        self.close(trial);
    }

    /// Closes a speculation and undoes what it did, newest first; `outer`
    /// undoes a change to state outside this struct.
    pub(crate) fn rollback(&mut self, m: Mark, trial: bool, mut outer: impl FnMut(Outer)) {
        while self.log.len() > m.log {
            let Some(u) = self.log.pop() else { break };
            self.reverse(u, &mut outer);
        }
        self.rollback_marks(m.marks);
        self.close(trial);
    }

    fn close(&mut self, trial: bool) {
        self.open = self.open.saturating_sub(1);
        self.trials = self.trials.saturating_sub(u32::from(trial));
        if self.open == 0 {
            self.log.clear();
            self.committed();
        }
    }

    /// Logs a change to state outside this struct.
    pub(crate) fn log_outer(&mut self, o: Outer) {
        if self.open > 0 {
            self.log.push(Undo::Outer(o));
        }
    }

    fn fact_set(&mut self, which: Fact) -> &mut HashSet<DefId> {
        let f = &mut self.v.facts;
        match which {
            Fact::Read => &mut f.reads,
            Fact::Call => &mut f.calls,
            Fact::Dispatch => &mut f.dispatch,
            Fact::Write => &mut f.writes,
        }
    }

    /// Adds `d` to an init fact set.
    pub(crate) fn add_fact(&mut self, which: Fact, d: DefId) {
        if self.fact_set(which).insert(d) && self.open > 0 {
            self.log.push(Undo::Fact(which, d));
        }
    }

    /// Records a row variable in bank `i`.
    pub(crate) fn bank_row(&mut self, i: usize, origin: crate::rows::RowOrigin, v: Ty) {
        let Some(bank) = self.v.row_banks.get_mut(i) else {
            return;
        };
        if bank.insert(origin.clone(), v).is_none() && self.open > 0 {
            self.log.push(Undo::RowBank(i, origin));
        }
    }

    /// The fields, to change with no log: for unit tests only.
    #[cfg(feature = "testing")]
    pub(crate) fn unlogged(&mut self) -> &mut Values {
        &mut self.v
    }

    /// Takes the init facts out when the body is done.
    pub(crate) fn take_facts(&mut self) -> crate::init::InitFacts {
        debug_assert_eq!(self.open, 0, "the facts are taken after every speculation");
        std::mem::take(&mut self.v.facts)
    }
}

/// A writer of the construction causes ([`Speculative::origins`]).
pub(crate) struct OriginsLog<'a> {
    o: &'a mut crate::report_origins::Origins,
    logging: bool,
}

impl OriginsLog<'_> {
    pub(crate) fn set_value(&mut self, value: Ref, cause: Option<crate::report_origins::Cause>) {
        self.o.set_value(value, cause, self.logging);
    }

    pub(crate) fn set_local(
        &mut self,
        local: LocalId,
        cause: Option<crate::report_origins::Cause>,
        at: u32,
    ) {
        self.o.set_local(local, cause, at, self.logging);
    }

    pub(crate) fn invalidate_before(&mut self, at: u32) {
        self.o.invalidate_before(at, self.logging);
    }

    pub(crate) fn begin_scope(&mut self) -> usize {
        self.o.begin_scope()
    }

    pub(crate) fn end_scope(&mut self, mark: usize) {
        self.o.end_scope(mark, self.logging);
    }
}
