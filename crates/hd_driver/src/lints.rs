//! What the linter finds in the modules of the root package
//! ([`crate::Packages::lints`]). It runs in hd, inside a module's check
//! (`selfhost/src/check/linted.hd`); here is the store of its findings.

use std::sync::OnceLock;

use hd_base::{Hash128, StableHasher};
use hd_cache::EntryKind;
use hd_diag::DiagBuf;

use crate::Run;
use crate::front::Found;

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

/// The key of the findings of a module whose `check` entry has key `check`.
/// The toolchain is in that one, and the linter in the toolchain.
fn lint_key(check: Hash128) -> Hash128 {
    let mut k = StableHasher::new("lint-v3");
    k.hash(check);
    k.finish()
}

impl Run<'_> {
    /// Whether the run lints module `m`.
    pub(crate) fn lints(&self, m: usize) -> bool {
        self.lints.is_some() && self.table.modules[m].package == 0
    }

    /// Takes the stored findings of module `m`, whose check has key `key`.
    pub(crate) fn lints_stored(&self, m: usize, key: Hash128) -> bool {
        let parts = self.lookup(EntryKind::Lint, lint_key(key));
        let rows = parts.as_ref().and_then(|parts| parts.first());
        if let Some(rows) = rows {
            self.found(Found::Lint, m, rows, false);
        }
        rows.is_some()
    }

    /// Takes the findings `rows` that the check of module `m` gave, and stores
    /// them under its key when there is one.
    pub(crate) fn lints_found(&self, m: usize, key: Option<Hash128>, rows: &[u8]) {
        self.found(Found::Lint, m, rows, false);
        if let Some(key) = key {
            self.put(EntryKind::Lint, lint_key(key), &[rows]);
        }
    }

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
