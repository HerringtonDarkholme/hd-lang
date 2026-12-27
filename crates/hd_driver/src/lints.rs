//! What the linter finds in the modules of the root package
//! ([`crate::Packages::lints`]). It runs in hd, inside a module's check
//! (`selfhost/src/check/linted.hd`); here are its placed findings.

use std::sync::OnceLock;

use hd_base::diag::DiagBuf;

use crate::Run;

/// The findings of a run that lints.
pub(crate) struct Lints {
    /// Those of each module, before any policy.
    findings: Vec<OnceLock<DiagBuf>>,
}

impl Lints {
    pub(crate) fn new(modules: usize) -> Lints {
        Lints {
            findings: (0..modules).map(|_| OnceLock::new()).collect(),
        }
    }
}

impl Run<'_> {
    /// Keeps the placed findings of module `m`, of which it has one kind: a
    /// module that the run lints is of the root package, and none of it was
    /// fetched.
    pub(crate) fn keep_findings(&self, m: usize, findings: DiagBuf) {
        if let Some(lints) = &self.lints {
            let _ = lints.findings[m].set(findings);
        }
    }

    /// Every module's findings, in source table order.
    pub(crate) fn lint_findings(&self) -> DiagBuf {
        let mut all = DiagBuf::default();
        for findings in self.lints.iter().flat_map(|lints| &lints.findings) {
            if let Some(findings) = findings.get() {
                all.append(findings);
            }
        }
        all
    }
}
