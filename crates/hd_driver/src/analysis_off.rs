//! The analysis hook of a build without the `analysis` feature, such as the
//! web compiler: no consumer can be attached. Each method is the no-op twin
//! of one in `analysis.rs`, so the run calls them without a feature gate.

use std::convert::Infallible;
use std::marker::PhantomData;

use hd_base::{Hash128, NodeIdx, StableHasher};
use hd_check::comparison::SourceFacts;
use hd_diag::DiagBuf;

use hd_resolve::facts::WrittenUse;
use hd_resolve::{Lookup, ModuleScope, Names, Src};

use crate::{Lines, Run};

/// No consumer exists.
pub(crate) struct Sink<'a>(Infallible, PhantomData<&'a ()>);

/// No consumer adds to a package result's key.
pub(crate) fn tag_result(k: &mut StableHasher, sink: Option<&Sink<'_>>) {
    match sink {
        None => k.u8(0),
        Some(sink) => match sink.0 {},
    }
}

/// No consumer names a finding.
pub(crate) fn code_of(sink: Option<&Sink<'_>>, _: &str) -> Option<hd_diag::Code> {
    sink.and_then(|s| match s.0 {})
}

/// A checked root module as the module hook reads it.
#[expect(dead_code, reason = "no consumer reads it")]
pub(crate) struct Linted<'v> {
    pub src: Src<'v>,
    pub names: Names<'v>,
    pub scope: &'v ModuleScope,
    pub lookup: &'v Lookup<'v>,
    pub facts: Option<&'v SourceFacts>,
    /// Its derivation blocks and the names that its headers write.
    pub blocks: &'v [NodeIdx],
    pub uses: &'v [WrittenUse],
}

/// No lint run exists.
pub(crate) struct Lint<'a>(Infallible, PhantomData<&'a ()>);

impl<'a> Lint<'a> {
    pub(crate) fn new(sink: Option<Sink<'a>>, _: usize) -> Option<Self> {
        sink.map(|sink| match sink.0 {})
    }
}

impl Run<'_> {
    /// Proves the run holds no lint state.
    fn no_lint(&self) {
        if let Some(lint) = &self.lint {
            match lint.0 {}
        }
    }

    pub(crate) fn collect_checked_facts(&self, _: usize) -> bool {
        self.no_lint();
        false
    }

    pub(crate) fn lint_runs(&self, _: usize) -> bool {
        self.no_lint();
        false
    }

    pub(crate) fn lint_cached(&self, _: usize, _: Hash128) -> Option<DiagBuf> {
        self.no_lint();
        None
    }

    pub(crate) fn lint_keep(&self, _: usize, _: DiagBuf) {
        self.no_lint();
    }

    #[cfg(feature = "rust-resolve")]
    pub(crate) fn lint_reads_uses(&self, _: usize) -> bool {
        self.no_lint();
        false
    }

    pub(crate) fn lint_module(&self, _: usize, _: &Linted<'_>) {
        self.no_lint();
    }

    pub(crate) fn lint_store(&self, _: usize, _: Hash128, _: &Lines<'_>) {
        self.no_lint();
    }

    pub(crate) fn lint_dbg_in_dependencies(&self) {
        self.no_lint();
    }

    pub(crate) fn lint_findings(&self) -> DiagBuf {
        self.no_lint();
        DiagBuf::default()
    }
}
