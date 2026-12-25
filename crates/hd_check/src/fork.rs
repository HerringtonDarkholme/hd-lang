//! A module's bodies checked on several threads (`crates/hd_tir/DESIGN.md`
//! §4.13.1). After M1, [`BodyCx::fork`] copies the module's checking state
//! once; each batch of bodies gets its own context from the copy
//! ([`BodyFork::cx`]), and after each body [`BodyCx::left`] takes what the
//! body added to that state. Folding those back in source order
//! ([`BodyCx::join`]) leaves the module's context as a serial check
//! would.

use std::cell::RefCell;
use std::sync::Arc;

use hd_base::{DefId, HashMap};
use hd_resolve::{Locals, Lookup, ModuleScope, Names, Src};
use hd_types::solver::{GlobalMemo, ImplView, Solver};

use crate::MethodIndex;
use crate::body::{BodyCx, TestsView};
use crate::dbg::DbgRef;
use crate::init::{InitFacts, ModuleInit};
use crate::results::Results;

/// A module's checking context without its cells, and a copy of their
/// state after M1, which every thread may read.
pub struct BodyFork<'a> {
    names: Names<'a>,
    src: Src<'a>,
    scope: &'a ModuleScope,
    lookup: &'a Lookup<'a>,
    impls: &'a ImplView<'a>,
    global: &'a GlobalMemo,
    solver: &'a dyn Solver,
    closure_sources: &'a dyn crate::closure_sources::ClosureSources,
    methods: Arc<MethodIndex>,
    init: ModuleInit,
    results: Results,
    locals: &'a Locals,
    traits_in_scope: Arc<crate::TraitsInScope>,
    file_name: &'a str,
    printed_module: &'a str,
    tests: Option<TestsView<'a>>,
    session: &'a [hd_base::PathId],
    fuel: u64,
    verify_tir: bool,
    ported: Option<&'a crate::ported::Ported>,
    collect_source_facts: bool,
    /// The completion probe the facts carry into each forked context,
    /// and whether they keep the facts of bodies with errors.
    probe: (Option<hd_base::NodeIdx>, bool),
    /// [`crate::comparison::SourceFacts::all_uses`].
    all_uses: bool,
}

// Every thread reads the one copy; `BodyLeft` comes back from them.
const _: fn() = || {
    fn shared<T: Sync>() {}
    fn sent<T: Send>() {}
    shared::<BodyFork<'static>>();
    sent::<BodyLeft>();
};

/// What one body checked in a forked context added to its module's
/// state.
pub struct BodyLeft {
    facts: HashMap<DefId, InitFacts>,
    crossing_roots: Vec<crate::crossing::Root>,
    dbg: Vec<DbgRef>,
    source_facts: crate::comparison::SourceFacts,
    named: Vec<DefId>,
    reads: Vec<DefId>,
}

impl<'a> BodyCx<'a> {
    /// A copy of this context for bodies checked on other threads. Taken
    /// after M1, when no body waits on another.
    #[must_use]
    pub fn fork(&self) -> BodyFork<'a> {
        let methods = self.methods.clone();
        BodyFork {
            names: self.names,
            src: self.src,
            scope: self.scope,
            lookup: self.lookup,
            impls: self.impls,
            global: self.global,
            solver: self.solver,
            closure_sources: self.closure_sources,
            methods,
            init: self.init.borrow().fork(),
            results: self.results.borrow().fork(),
            locals: self.locals,
            traits_in_scope: self.traits_in_scope.clone(),
            file_name: self.file_name,
            printed_module: self.printed_module,
            tests: self.tests,
            session: self.session,
            fuel: self.fuel,
            verify_tir: self.verify_tir,
            ported: self.ported,
            collect_source_facts: self.source_facts.is_some(),
            probe: self.source_facts.as_ref().map_or((None, false), |f| {
                let f = f.borrow();
                (f.probe, f.with_errors)
            }),
            all_uses: self
                .source_facts
                .as_ref()
                .is_some_and(|f| f.borrow().all_uses),
        }
    }

    /// What the bodies checked in this forked context added since the
    /// last call.
    #[must_use]
    pub fn left(&self) -> BodyLeft {
        let (named, reads) = self.results.borrow_mut().drain();
        let (facts, crossing_roots) = {
            let mut init = self.init.borrow_mut();
            (
                std::mem::take(&mut init.facts),
                std::mem::take(&mut init.crossing_roots),
            )
        };
        BodyLeft {
            facts,
            crossing_roots,
            dbg: self.dbg_refs.take(),
            source_facts: self
                .source_facts
                .as_ref()
                .map_or_else(crate::comparison::SourceFacts::default, RefCell::take),
            named,
            reads,
        }
    }

    /// Adds what a body checked in a forked context left, as if it had
    /// been checked in this one.
    pub fn join(&self, left: BodyLeft) {
        self.init.borrow_mut().facts.extend(left.facts);
        (self.init.borrow_mut().crossing_roots).extend(left.crossing_roots);
        if let Some(sink) = &self.source_facts {
            sink.borrow_mut().extend(left.source_facts);
        }
        {
            let mut refs = self.dbg_refs.borrow_mut();
            for r in left.dbg {
                if !refs.contains(&r) {
                    refs.push(r);
                }
            }
        }
        self.results.borrow_mut().join(self, left.named, left.reads);
    }
}

impl<'a> BodyFork<'a> {
    /// A context for one batch of bodies, on any thread.
    #[must_use]
    pub fn cx(&self) -> BodyCx<'a> {
        BodyCx {
            names: self.names,
            src: self.src,
            scope: self.scope,
            lookup: self.lookup,
            impls: self.impls,
            global: self.global,
            solver: self.solver,
            closure_sources: self.closure_sources,
            methods: self.methods.clone(),
            init: RefCell::new(self.init.fork()),
            results: RefCell::new(self.results.fork()),
            dbg_refs: RefCell::default(),
            source_facts: self.collect_source_facts.then(|| {
                RefCell::new(crate::comparison::SourceFacts {
                    probe: self.probe.0,
                    with_errors: self.probe.1,
                    all_uses: self.all_uses,
                    ..Default::default()
                })
            }),
            locals: self.locals,
            enclosing: std::cell::OnceCell::new(),
            instantiations: RefCell::default(),
            traits_in_scope: self.traits_in_scope.clone(),
            file_name: self.file_name,
            printed_module: self.printed_module,
            tests: self.tests,
            session: self.session,
            fuel: self.fuel,
            verify_tir: self.verify_tir,
            ported: self.ported,
        }
    }
}
