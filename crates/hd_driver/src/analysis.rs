//! Optional post-verification analysis: the hook a lint run attaches and
//! its per-module findings cache. The walk and every rule live in the
//! consumer; a plain check or build attaches none and does no analysis work.

use std::sync::OnceLock;

use crate::check::comparison::SourceFacts;
use hd_base::unsupported::{NotImplemented, Stage};
use hd_base::{FileId, Hash128, NodeIdx, Span, StableHasher};
use hd_cache::EntryKind;
use hd_diag::{Code, DiagBuf, FixSafety, Severity};
use hd_iface::Src;
use hd_iface::facts::{DeclView, WrittenUse};
use hd_iface::{Lookup, ModuleScope, Names};
use hd_project::MainSite;

use crate::{Lines, Reader, Run, Writer, diag_rows, u32_of};

/// What an analysis consumer asks a run to collect beyond a plain check.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Requests(u8);

impl Requests {
    pub const NONE: Self = Self(0);
    /// Call [`AnalysisSink::module`] for each verified root module.
    pub const MODULE: Self = Self(1 << 0);
    /// Record checked body facts, and call the module hook.
    pub const CHECKED: Self = Self(1 << 1);
    /// Give the module hook the module's declarations, and call it.
    pub const DERIVATIONS: Self = Self(1 << 2);
    /// Find each root module's `main` site, and call the module hook.
    pub const MAIN_SITE: Self = Self(1 << 3);
    /// Call [`AnalysisSink::fetched_debug`] for fetched packages.
    pub const FETCHED_DEBUG: Self = Self(1 << 4);
    const PER_MODULE: Self =
        Self(Self::MODULE.0 | Self::CHECKED.0 | Self::DERIVATIONS.0 | Self::MAIN_SITE.0);

    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// Whether the run calls the module hook.
    #[must_use]
    const fn per_module(self) -> bool {
        self.0 & Self::PER_MODULE.0 != 0
    }
}

/// A checked root module as the module hook reads it.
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

/// One verified root module with the facts its run collected.
#[derive(Clone, Copy)]
pub struct Module<'v> {
    pub src: Src<'v>,
    pub path: &'v str,
    /// The checked body facts, when the consumer asked for them.
    pub facts: Option<&'v SourceFacts>,
    /// The module's scope, items and derivation blocks, for the written
    /// names and decorators the derivation lints read, when the consumer
    /// asked for them.
    pub decls: Option<DeclView<'v>>,
    /// The declarations and members the module's headers name, with
    /// [`Self::decls`]; its bodies' are in [`Self::facts`].
    pub uses: &'v [WrittenUse],
    pub main_site: Option<MainSite>,
}

/// A read-only consumer of verified modules.
pub trait AnalysisSink: Sync {
    fn requests(&self) -> Requests;
    /// What its findings depend on besides the module and this compiler's
    /// own code, such as the program that finds them. Cached findings are
    /// keyed by it.
    fn identity(&self) -> Hash128;
    /// Resolves a stable diagnostic name from a policy-free cache entry.
    fn diagnostic_code(&self, name: &str) -> Option<Code>;
    /// One verified root module without errors.
    ///
    /// # Errors
    /// Why the consumer failed: an internal error of the run, which keeps
    /// no findings of the module.
    fn module(&self, module: &Module<'_>, out: &mut DiagBuf) -> Result<(), String>;
    /// The first cached `dbg` reference, at `span` in `src`, of one fetched
    /// package.
    ///
    /// # Errors
    /// Why the consumer failed, as [`Self::module`].
    fn fetched_debug(
        &self,
        package: &str,
        span: Span,
        src: Src<'_>,
        out: &mut DiagBuf,
    ) -> Result<(), String>;
}

/// The consumer a run attaches.
pub(crate) type Sink<'a> = &'a dyn AnalysisSink;

/// Adds a run's consumer to its package result's key: none is 0, else its
/// requests and its identity.
pub(crate) fn tag_result(k: &mut StableHasher, sink: Option<&Sink<'_>>) {
    match sink {
        None => k.u8(0),
        Some(sink) => {
            k.u8(1 | (sink.requests().0 << 1));
            k.hash(sink.identity());
        }
    }
}

/// A stored finding's code, by the stable name the consumer gave it.
pub(crate) fn code_of(sink: Option<&Sink<'_>>, name: &str) -> Option<Code> {
    sink?.diagnostic_code(name)
}

/// The attached consumer, what it asked for, and each module's findings.
pub(crate) struct Lint<'a> {
    sink: Sink<'a>,
    requests: Requests,
    /// `None` for a module on which the consumer failed.
    findings: Vec<OnceLock<Option<DiagBuf>>>,
}

impl<'a> Lint<'a> {
    /// The run's lint state for `modules` modules; none when no consumer is
    /// attached or it asks for nothing.
    pub(crate) fn new(sink: Option<Sink<'a>>, modules: usize) -> Option<Self> {
        let sink = sink?;
        let requests = sink.requests();
        (requests != Requests::NONE).then(|| Self {
            sink,
            requests,
            findings: (0..modules).map(|_| OnceLock::new()).collect(),
        })
    }

    /// The findings' key of a module whose Check entry has key `check`.
    fn key(&self, check: Hash128) -> Hash128 {
        let mut k = StableHasher::new("lint-v2");
        k.hash(check);
        k.hash(self.sink.identity());
        k.finish()
    }
}

/// The run's analysis hooks. A plain check or build attaches no consumer,
/// so each is one `None` test.
impl Run<'_> {
    /// The lint state, when `m` is a root module and the consumer asked for
    /// all of `requests`.
    fn lint_on(&self, m: usize, requests: Requests) -> Option<&Lint<'_>> {
        self.lint
            .as_ref()
            .filter(|lint| self.table.modules[m].package == 0 && lint.requests.contains(requests))
    }

    /// Whether root module `m`'s check records the checked facts.
    pub(crate) fn collect_checked_facts(&self, m: usize) -> bool {
        self.lint_on(m, Requests::CHECKED).is_some()
    }

    /// Whether the module hook runs on root module `m`.
    pub(crate) fn lint_runs(&self, m: usize) -> bool {
        self.lint_on(m, Requests::NONE)
            .is_some_and(|lint| lint.requests.per_module())
    }

    /// Root module `m`'s cached findings, when the hook runs on it. Typed
    /// facts are not persisted in Check entries, so a miss rechecks the
    /// root module's bodies; dependencies keep their Check hits.
    pub(crate) fn lint_cached(&self, m: usize, key: Hash128) -> Option<DiagBuf> {
        let lint = self.lint.as_ref().filter(|_| self.lint_runs(m))?;
        let sections = self.lookup(EntryKind::Lint, lint.key(key))?;
        let [bytes] = sections.as_slice() else {
            return None;
        };
        decode_cache(
            bytes.as_ref(),
            &self.lines(m),
            FileId::from_raw(u32_of(m)),
            lint.sink,
        )
    }

    /// Keeps root module `m`'s findings from its cache entry.
    pub(crate) fn lint_keep(&self, m: usize, findings: DiagBuf) {
        if let Some(lint) = &self.lint {
            let _ = lint.findings[m].set(Some(findings));
        }
    }

    /// Keeps what the consumer found in module `m`, or reports why it
    /// failed.
    fn lint_found(&self, lint: &Lint<'_>, m: usize, found: Result<(), String>, findings: DiagBuf) {
        let kept = match found {
            Ok(()) => Some(findings),
            Err(why) => {
                self.stage::<()>(Stage::Body, Err(NotImplemented::bug(Stage::Body, why)));
                None
            }
        };
        let _ = lint.findings[m].set(kept);
    }

    /// Runs the module hook on root module `m`, checked without errors.
    pub(crate) fn lint_module(&self, m: usize, of: &Linted<'_>) {
        let Some(lint) = self.lint.as_ref().filter(|_| self.lint_runs(m)) else {
            return;
        };
        let mut findings = DiagBuf::default();
        let derives = self.lint_on(m, Requests::DERIVATIONS).is_some();
        let found = lint.sink.module(
            &Module {
                src: of.src,
                path: &self.table.modules[m].path,
                facts: of.facts,
                decls: derives.then(|| {
                    let unit = self.table.modules[m].unit;
                    DeclView::new(of.names, unit, of.scope, of.lookup, of.blocks)
                }),
                uses: if derives { of.uses } else { &[] },
                main_site: self.main_site(m),
            },
            &mut findings,
        );
        self.lint_found(lint, m, found, findings);
    }

    /// Root module `m`'s `main` site, when the consumer asked for it.
    fn main_site(&self, m: usize) -> Option<MainSite> {
        self.lint_on(m, Requests::MAIN_SITE)?;
        let module = &self.table.modules[m];
        let skim = &self.skim_of(m).file;
        let (lo, hi, public) = skim
            .public_main
            .map(|(lo, hi)| (lo, hi, true))
            .or_else(|| skim.private_main.map(|(lo, hi)| (lo, hi, false)))?;
        Some(MainSite {
            span: Span {
                file: module.file,
                lo,
                hi,
            },
            public,
            entry_module: self.entry_module(m),
            make_public_exact: !self
                .table
                .modules
                .iter()
                .enumerate()
                .any(|(other, candidate)| {
                    candidate.package == 0 && self.skim_of(other).file.public_main.is_some()
                }),
            role: module.role,
            entry: module.entry,
            source_root: self.table.files[module.file.idx()].starts_with("src/"),
        })
    }

    /// Stores root module `m`'s findings beside its Check entry `key`.
    pub(crate) fn lint_store(&self, m: usize, key: Hash128, lines: &Lines<'_>) {
        let Some(lint) = self.lint_on(m, Requests::NONE) else {
            return;
        };
        let empty = Some(DiagBuf::default());
        let Some(findings) = lint.findings[m].get().unwrap_or(&empty) else {
            return;
        };
        if let Some(bytes) = encode_cache(findings, lines, FileId::from_raw(u32_of(m))) {
            self.put(EntryKind::Lint, lint.key(key), &[&bytes]);
        }
    }

    /// Sends each fetched package's first cached `dbg` reference to the
    /// consumer. Dependency bodies stay on ordinary Check cache hits; the
    /// reference comes from the cached section.
    pub(crate) fn lint_dbg_in_dependencies(&self) {
        let Some(lint) = self
            .lint
            .as_ref()
            .filter(|lint| lint.requests.contains(Requests::FETCHED_DEBUG))
        else {
            return;
        };
        let mut warned = vec![false; self.table.packages.len()];
        for (m, module) in self.table.modules.iter().enumerate() {
            let package = usize::from(module.package);
            if !self.fetched.get(package).copied().unwrap_or(false) {
                continue;
            }
            let Some(reference) = self.dbg_refs[m].get().and_then(|refs| refs.first()) else {
                continue;
            };
            if !std::mem::replace(&mut warned[package], true) {
                let mut findings = DiagBuf::default();
                let found = lint.sink.fetched_debug(
                    &self.table.packages[package],
                    reference.span,
                    self.src(m),
                    &mut findings,
                );
                self.lint_found(lint, m, found, findings);
            }
        }
    }

    /// Every module's findings, in source table order.
    pub(crate) fn lint_findings(&self) -> DiagBuf {
        let mut all = DiagBuf::default();
        for findings in self.lint.iter().flat_map(|lint| &lint.findings) {
            if let Some(Some(findings)) = findings.get() {
                all.append(findings);
            }
        }
        all
    }
}

/// The offset `at` of the file as its code line and the bytes into it.
fn write_at(w: &mut Writer, lines: &Lines<'_>, at: u32) {
    let line = lines.starts.partition_point(|&s| s <= at).checked_sub(1);
    w.u32(line.map_or(u32::MAX, u32_of));
    w.u32(line.map_or(at, |k| at - lines.starts[k]));
}

/// Writes every row of `diags`; `labels` writes row `i`'s labels.
fn write_rows(
    w: &mut Writer,
    diags: &DiagBuf,
    lines: &Lines<'_>,
    mut labels: impl FnMut(&mut Writer, usize),
) {
    w.len_of(&diags.code);
    for i in 0..diags.len() {
        w.str(diags.code[i].as_str());
        w.u8(u8::from(diags.severity[i] == Severity::Warning));
        write_at(w, lines, diags.primary[i].lo);
        write_at(w, lines, diags.primary[i].hi);
        w.str(diags.get_text(diags.message[i]));
        let fixes = diags.fixes[i];
        w.u32(fixes.len);
        for f in fixes.start..fixes.start + fixes.len {
            let f = f as usize;
            w.str(diags.get_text(diags.fix_title[f]));
            w.u8(u8::from(diags.fix_safety[f] == FixSafety::Suggestion));
            let edits = diags.fix_edits[f];
            w.u32(edits.len);
            for e in &diags.edits[edits.range()] {
                write_at(w, lines, e.span.lo);
                write_at(w, lines, e.span.hi);
                w.str(diags.get_text(e.text));
            }
        }
        labels(w, i);
    }
}

/// Encodes one module's policy-free findings with line-relative spans.
fn encode_cache(findings: &DiagBuf, lines: &Lines<'_>, file: FileId) -> Option<Vec<u8>> {
    let foreign = |span: &Span| span.file != file;
    if findings.primary.iter().any(foreign)
        || findings.edits.iter().any(|e| foreign(&e.span))
        || (0..findings.len()).any(|i| findings.labels(i).iter().any(|(s, _)| foreign(s)))
    {
        return None;
    }
    let mut w = Writer::default();
    write_rows(&mut w, findings, lines, |w, i| {
        w.len_of(findings.labels(i));
        for (span, message) in findings.labels(i) {
            write_at(w, lines, span.lo);
            write_at(w, lines, span.hi);
            w.str(message);
        }
    });
    Some(w.bytes)
}

/// Decodes [`encode_cache`] against the current source line starts.
fn decode_cache(
    bytes: &[u8],
    lines: &Lines<'_>,
    file: FileId,
    sink: &dyn AnalysisSink,
) -> Option<DiagBuf> {
    let mut r = Reader::new(bytes);
    let code = |name: &str| sink.diagnostic_code(name);
    let findings = diag_rows::read_rows(&mut r, lines, file, code, |r, findings| {
        for _ in 0..r.count() {
            findings.add_label(diag_rows::read_span(r, lines, file), r.str());
        }
        Some(())
    })?;
    r.ok().then_some(findings)
}
