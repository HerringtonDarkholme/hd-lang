//! What the linter finds in the modules of the root package
//! ([`crate::Packages::lints`]). It runs in hd, inside a module's check
//! (`selfhost/src/check/linted.hd`); here are the store of its findings and
//! the two facts of a run that it is told: where a `main` stands, and which
//! fetched package names `dbg`.

use std::sync::OnceLock;

use hd_base::{Hash128, StableHasher};
use hd_cache::EntryKind;
use hd_diag::{Code, DiagBuf, Severity};
use hd_project::Role;

use crate::Run;

/// The findings of a run that lints.
pub(crate) struct Lints {
    /// Those of each module, before any policy.
    findings: Vec<OnceLock<DiagBuf>>,
    /// Whether the root package has a public `main`.
    public_main: OnceLock<bool>,
}

impl Lints {
    pub(crate) fn new(modules: usize) -> Lints {
        Lints {
            findings: (0..modules).map(|_| OnceLock::new()).collect(),
            public_main: OnceLock::new(),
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
        self.lookup(EntryKind::Lint, lint_key(key))
            .and_then(|parts| self.keep_findings(m, parts.first()?.as_ref()))
            .is_some()
    }

    /// Takes the findings `rows` that the check of module `m` gave, and stores
    /// them under its key when there is one. `None` when they do not read.
    pub(crate) fn lints_found(&self, m: usize, key: Option<Hash128>, rows: &[u8]) -> Option<()> {
        self.keep_findings(m, rows)?;
        if let Some(key) = key {
            self.put(EntryKind::Lint, lint_key(key), &[rows]);
        }
        Some(())
    }

    fn keep_findings(&self, m: usize, rows: &[u8]) -> Option<()> {
        let findings = self.check_rows(m, rows)?;
        let _ = self.lints.as_ref()?.findings[m].set(findings);
        Some(())
    }

    /// What a job for bodies says of module `m`'s written `main`: `main_site`
    /// of `selfhost/src/resolve/world.hd`. Cost: one pass over the package's
    /// modules a run.
    pub(crate) fn main_line(&self, m: usize) -> Option<String> {
        let module = &self.table.modules[m];
        let skim = &self.skim_of(m).file;
        let (lo, hi, public) = skim
            .public_main
            .map(|(lo, hi)| (lo, hi, 1))
            .or_else(|| skim.private_main.map(|(lo, hi)| (lo, hi, 0)))?;
        let another = *self.lints.as_ref()?.public_main.get_or_init(|| {
            let mut root = (self.table.modules.iter().enumerate()).filter(|(_, m)| m.package == 0);
            root.any(|(m, _)| self.skim_of(m).file.public_main.is_some())
        });
        let role = match module.role {
            Role::Lib => "lib",
            Role::Exe => "exe",
            Role::Test => "test",
            Role::Task => "task",
        };
        let source_root = self.table.files[module.file.idx()].starts_with("src/");
        let [entry_module, exact, entry, source_root] =
            [self.entry_module(m), !another, module.entry, source_root].map(u8::from);
        Some(format!(
            "main {lo} {hi} {public} {entry_module} {exact} {role} {entry} {source_root}"
        ))
    }

    /// Finds the first `dbg` of each fetched package (`dbg-in-dependency`).
    /// Its place is in the `check` entries, so no body is checked for it.
    pub(crate) fn dbg_in_dependencies(&self) {
        let Some(lints) = &self.lints else { return };
        let mut warned = vec![false; self.table.packages.len()];
        for (m, module) in self.table.modules.iter().enumerate() {
            let package = usize::from(module.package);
            if !self.fetched.get(package).copied().unwrap_or(false) {
                continue;
            }
            let Some(reference) = self.dbg_refs[m].get().and_then(|refs| refs.first()) else {
                continue;
            };
            if std::mem::replace(&mut warned[package], true) {
                continue;
            }
            let found = (self.files.stages.hold(None, None))
                .and_then(|mut front| front.fetched(&self.table.packages[package]));
            if let Some((code, message)) = self.stage(hd_base::Stage::Body, found) {
                let mut findings = DiagBuf::default();
                findings.push(code, Severity::Warning, reference.span, &message);
                let _ = lints.findings[m].set(findings);
            }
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

/// The finding of a fetched package's `dbg`, as the front stage words it.
pub(crate) fn read_fetched(r: &mut hd_base::wire::Reader<'_>) -> Option<(Code, String)> {
    Some((Code::from_name(r.str())?, r.str().to_owned()))
}
