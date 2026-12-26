//! The linter (`selfhost/src/lint`), an hd program that `hd lint` runs. This
//! is the compiler's half of its jobs (`selfhost/src/lint/jobs.hd`): it
//! sends each checked module with the facts and declarations that the
//! module's own syntax asks about, and reads the findings. The rules, their
//! messages and the policy are the program's.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, Hash128, NodeIdx, SliceSort as _, Span};
use hd_diag::{Code, DiagBuf, Severity};
use hd_driver::Output;
use hd_driver::analysis::{AnalysisSink, Module, Requests};
use hd_driver::check::comparison::SourceFacts;
use hd_iface::facts::{DeclView, WrittenUse};
use hd_iface::{ItemData, Src};
use hd_project::{LintNames, LintTable, MainSite, Role};
use hd_syntax::{NodeRef, SyntaxKind, TokenKind};

use crate::selfhost::start_linter;
use crate::stage_jobs::Jobs;

/// The jobs, by their number (`jobs.hd`).
const POLICY: u8 = 0;
const MODULE: u8 = 1;
const FETCHED: u8 = 2;
const SELECT: u8 = 3;
const LINKS: u8 = 4;

/// A level as the program numbers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Level {
    Allow = 1,
    Warn = 2,
    Deny = 3,
}

/// One linter for the modules of a command, and the command's levels.
///
/// cost: one instance, so the driver's threads take turns in it.
pub(crate) struct Linter {
    jobs: Mutex<Jobs>,
    /// The program's bytes, which its findings depend on.
    program: Hash128,
    /// The `--allow`, `--warn` and `--deny` names, as written.
    levels: Vec<(String, Level)>,
}

/// The levels of one package, as the program gave them.
pub(crate) struct Policy {
    levels: Vec<u8>,
    /// No lint can report.
    pub all_allow: bool,
    /// `broken-doc-link` cannot.
    pub allows_links: bool,
}

/// Why there is no policy.
pub(crate) struct PolicyError {
    /// The line of the manifest at fault, or none for the command's levels
    /// and for a linter that failed.
    pub line: Option<usize>,
    pub message: String,
}

/// Why a selection failed.
pub(crate) enum Refused {
    /// Invalid `# lint-allow:` comments: each one's file, line and message.
    Allows(Vec<(usize, usize, String)>),
    /// The linter is not there, or it failed.
    Stage(String),
}

fn len(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn job(number: u8) -> Writer {
    let mut w = Writer::default();
    w.u8(number);
    w
}

fn flags(all: &[bool]) -> u8 {
    all.iter()
        .rev()
        .fold(0, |flags, &set| flags << 1 | u8::from(set))
}

/// What a job gives: its answer, or the errors of one it refuses.
type Answer = Result<Vec<u8>, Vec<u8>>;

impl Linter {
    pub(crate) fn new(levels: Vec<(String, Level)>) -> Linter {
        Linter {
            jobs: Mutex::new(Jobs::new("linter", start_linter)),
            program: hd_base::hash128(hd_stages::LINT),
            levels,
        }
    }

    pub(crate) fn levels(&self) -> &[(String, Level)] {
        &self.levels
    }

    fn run(&self, job: Writer) -> Result<Answer, String> {
        let mut jobs = self.jobs.lock().unwrap_or_else(PoisonError::into_inner);
        match jobs.run(job.bytes)? {
            [Some(answer), ..] => Ok(Ok(answer)),
            [None, Some(errors), ..] => Ok(Err(errors)),
            _ => Err(jobs.failed("it gave no column")),
        }
    }

    /// The answer of a job the program never refuses.
    fn answer(&self, job: Writer) -> Result<Vec<u8>, String> {
        self.run(job)?
            .map_err(|_| "the linter failed: it refused its job".to_owned())
    }

    /// What a stored report of this linter depends on besides the package.
    pub(crate) fn tag(&self, k: &mut hd_base::StableHasher) {
        k.hash(self.program);
        k.str(&format!("{:?}", self.levels));
    }

    /// The levels of a package whose `[lint]` table is `manifest`, with the
    /// command's over them.
    pub(crate) fn policy(&self, manifest: Option<&LintTable>) -> Result<Policy, PolicyError> {
        let failed = |message| PolicyError {
            line: None,
            message,
        };
        let mut w = job(POLICY);
        w.u8(u8::from(manifest.is_some()));
        if let Some(table) = manifest {
            w.u8(u8::from(table.table));
            w.u32(table.line);
            for names in [&table.allow, &table.warn, &table.deny] {
                write_names(&mut w, names.as_ref());
            }
        }
        w.len_of(&self.levels);
        for (name, level) in &self.levels {
            w.str(name);
            w.u8(*level as u8);
        }
        match self.run(w).map_err(failed)? {
            Ok(answer) => {
                let mut r = Reader::new(&answer);
                let levels = r.blob().to_vec();
                let [all_allow, allows_links] = [r.u8() == 1, r.u8() == 1];
                whole(&r).map_err(failed)?;
                Ok(Policy {
                    levels,
                    all_allow,
                    allows_links,
                })
            }
            Err(errors) => {
                let mut r = Reader::new(&errors);
                let line = r.u32() as usize;
                Err(PolicyError {
                    line: (line > 0).then_some(line),
                    message: r.str().to_owned(),
                })
            }
        }
    }

    /// The findings of `out`'s analysis that `policy` keeps, at its levels:
    /// those its `# lint-allow:` comments do not cover. Only the comments of
    /// the `selected` files are read.
    ///
    /// cost: one copy of each selected text, and what `jobs.hd` states.
    pub(crate) fn select(
        &self,
        policy: &Policy,
        out: &Output,
        selected: &[bool],
    ) -> Result<DiagBuf, Refused> {
        let mut w = job(SELECT);
        w.blob(&policy.levels);
        let texts: Vec<_> = (selected.iter().enumerate())
            .filter(|(_, selected)| **selected)
            .filter_map(|(file, _)| Some((file, out.texts.get(file)?)))
            .collect();
        w.len_of(&texts);
        for (file, text) in texts {
            w.u32(len(file));
            w.str(text);
        }
        let findings = &out.analysis_diags;
        w.u32(len(findings.len()));
        for (code, span) in findings.code.iter().zip(&findings.primary) {
            w.str(code.as_str());
            w.u32(span.file.raw());
            w.u32(span.lo);
            w.u32(span.hi);
        }
        let verdicts = match self.run(w).map_err(Refused::Stage)? {
            Ok(verdicts) => verdicts,
            Err(errors) => {
                let mut r = Reader::new(&errors);
                let list = (0..r.count())
                    .map(|_| (r.u32() as usize, r.u32() as usize, r.str().to_owned()))
                    .collect();
                whole(&r).map_err(Refused::Stage)?;
                return Err(Refused::Allows(list));
            }
        };
        if verdicts.len() != findings.len() {
            return Err(Refused::Stage(
                "the linter failed: its verdicts are not its findings'".to_owned(),
            ));
        }
        let mut kept = DiagBuf::default();
        for (row, verdict) in verdicts.into_iter().enumerate() {
            let Some(severity) = severity(verdict) else {
                continue;
            };
            kept.append_row(findings, row);
            if let Some(last) = kept.severity.last_mut() {
                *last = severity;
            }
        }
        Ok(kept)
    }

    /// The severity and message of each broken documentation link, a name
    /// and whether its item is private.
    pub(crate) fn links(
        &self,
        policy: &Policy,
        broken: &[(&str, bool)],
    ) -> Result<Vec<Option<(Severity, String)>>, String> {
        if broken.is_empty() {
            return Ok(Vec::new());
        }
        let mut w = job(LINKS);
        w.blob(&policy.levels);
        w.len_of(broken);
        for (name, private) in broken {
            w.str(name);
            w.u8(u8::from(*private));
        }
        let answer = self.answer(w)?;
        let mut r = Reader::new(&answer);
        let found = broken
            .iter()
            .map(|_| severity(r.u8()).map(|severity| (severity, r.str().to_owned())))
            .collect();
        whole(&r)?;
        Ok(found)
    }

    /// Runs a job whose answer is findings of the file of `src`.
    fn find(&self, job: Writer, src: Src<'_>, out: &mut DiagBuf) -> Result<(), String> {
        let answer = self.answer(job)?;
        let found = hd_syntax::columns::decode_diagnostics(&answer, len(src.text.len()))
            .map_err(|e| format!("the linter failed: {}", e.0))?;
        let here = |span: Span| Span {
            file: src.file,
            ..span
        };
        for d in &found {
            // The policy sets the severity.
            out.push(d.code, Severity::Warning, here(d.primary), &d.message);
            for fix in &d.fixes {
                let edits: Vec<_> = (fix.edits.iter())
                    .map(|(span, text)| (here(*span), text.as_str()))
                    .collect();
                out.add_fix(&fix.message, fix.safety, &edits);
            }
        }
        Ok(())
    }
}

/// An answer read to its end, and no further.
fn whole(r: &Reader<'_>) -> Result<(), String> {
    if r.ok() && r.at_end() {
        Ok(())
    } else {
        Err("the linter failed: it gave a malformed answer".to_owned())
    }
}

fn severity(verdict: u8) -> Option<Severity> {
    match verdict {
        0 => None,
        1 => Some(Severity::Warning),
        _ => Some(Severity::Error),
    }
}

fn write_names(w: &mut Writer, names: Option<&LintNames>) {
    w.u8(u8::from(names.is_some()));
    let Some(names) = names else { return };
    w.u32(names.line);
    w.u8(u8::from(names.names.is_some()));
    if let Some(names) = &names.names {
        w.len_of(names);
        for name in names {
            w.str(name);
        }
    }
}

fn write_nodes(w: &mut Writer, nodes: &[NodeIdx]) {
    w.len_of(nodes);
    for node in nodes {
        w.u32(node.raw());
    }
}

/// The checked facts, in the order `read_facts` reads them. An absent
/// index is all ones, and so is an absent primitive type.
///
/// cost: O(the facts).
fn write_facts(w: &mut Writer, facts: &SourceFacts) {
    w.len_of(&facts.comparisons);
    for c in &facts.comparisons {
        w.u32(c.node.raw());
        w.u8(c.left.map_or(u8::MAX, |p| p as u8));
        w.u8(c.right.map_or(u8::MAX, |p| p as u8));
    }
    w.len_of(&facts.bindings);
    for b in &facts.bindings {
        for id in [b.body.raw(), b.local.raw(), b.node.raw(), b.name.raw()] {
            w.u32(id);
        }
        let mutability = b.mutability.as_ref();
        w.u8(flags(&[
            b.read,
            b.unbound_disposable,
            mutability.is_some(),
            mutability.is_some_and(|m| m.primitive),
            mutability.is_some_and(|m| m.address_taken),
        ]));
        if let Some(m) = mutability {
            w.u32(m.pattern.raw());
        }
    }
    w.len_of(&facts.patterns);
    for p in &facts.patterns {
        w.u32(p.node.raw());
        w.str(&p.variant);
        w.len_of(&p.fields);
        for field in &p.fields {
            w.str(field);
        }
        w.len_of(&p.subs);
        for sub in &p.subs {
            w.u32(sub.unwrap_or(NodeIdx::NONE).raw());
        }
    }
    write_nodes(w, &facts.unreachable);
    w.len_of(&facts.parameter_writes);
    for p in &facts.parameter_writes {
        for node in [p.body, p.parameter, p.write] {
            w.u32(node.raw());
        }
    }
    w.len_of(&facts.discarded);
    for d in &facts.discarded {
        w.u32(d.node.raw());
        w.u32(d.selected.unwrap_or(DefId::NONE).raw());
        w.u8(flags(&[
            d.effect_free,
            d.prelude_debug,
            d.unbound_disposable,
            d.standard_debug,
            d.standard_dbg,
        ]));
    }
    write_nodes(w, &facts.nested_steps);
}

/// The names whose items the derivation lints ask for (`derive.hd`): the
/// arguments of the decorators of each top-level declaration, quoted or
/// not, and the names of the types in the header of each `impl`.
///
/// cost: the nodes and tokens of those arguments and types.
fn asked_names<'s>(src: &Src<'s>) -> Vec<&'s str> {
    let mut names = Vec::new();
    for item in src.root().children() {
        for part in item.children() {
            if part.kind() == SyntaxKind::Decorator {
                let arguments = Src::child(part, SyntaxKind::CallExpr)
                    .and_then(|call| Src::child(call, SyntaxKind::ArgumentList));
                let arguments = arguments.into_iter().flat_map(NodeRef::children);
                names.extend(arguments.map(|argument| {
                    let span = src.span(argument);
                    src.text[span.lo as usize..span.hi as usize].trim_matches('"')
                }));
            } else if item.kind() == SyntaxKind::ImplDecl && part.kind().is_type() {
                let words = part.direct_tokens().filter(|token| {
                    matches!(
                        src.tkind(*token),
                        Some(TokenKind::Ident | TokenKind::RawIdent | TokenKind::KwSelfType)
                    )
                });
                names.extend(words.map(|token| src.text(token)));
            }
        }
    }
    names.sort_stable();
    names.dedup();
    names
}

/// The declarations, in the order `read_tables` reads them: the deprecated
/// `uses` of this file and the names their messages write, the derivation
/// blocks, the items of the [`asked_names`], and the derives of the types
/// among those.
///
/// cost: one mark lookup per use; one lookup per asked name; and, when a
/// name is a type, one pass over the module's own items. The unit's derives
/// are found through an index made once per unit.
fn write_decls<'u>(
    w: &mut Writer,
    src: &Src<'_>,
    decls: DeclView<'_>,
    uses: impl Iterator<Item = &'u WrittenUse>,
) {
    let marked: Vec<_> = uses
        .filter(|used| used.span.file == src.file)
        .filter_map(|used| Some((used, decls.deprecation(used)?)))
        .collect();
    w.len_of(&marked);
    for (used, mark) in &marked {
        for id in [used.owner.raw(), used.def.raw(), used.span.lo, used.span.hi] {
            w.u32(id);
        }
        w.len_of(&used.member);
        for &name in &used.member {
            w.str(decls.text(name));
        }
        w.u8(u8::from(mark.message.is_some()));
        if let Some(why) = mark.message {
            w.str(decls.text(why));
        }
    }
    let mut defs: Vec<_> = marked.iter().map(|(used, _)| used.def.raw()).collect();
    defs.sort_stable();
    defs.dedup();
    w.len_of(&defs);
    for raw in defs {
        let def = DefId::from_raw(raw);
        w.u32(raw);
        w.str(&decls.used_name(def));
        w.u8(u8::from(decls.is_module(def)));
    }
    write_nodes(w, decls.derivation_blocks());
    let items: BTreeMap<_, _> = asked_names(src)
        .into_iter()
        .filter_map(|name| Some((name, decls.item_named(name)?)))
        .collect();
    w.u32(len(items.len()));
    for (name, (def, item)) in &items {
        w.str(name);
        w.u32(def.raw());
        w.u32(decls.package_of(*def).raw());
        w.u8(match item.data {
            ItemData::Struct { .. } => 0,
            ItemData::Enum { .. } => 1,
            ItemData::Trait { .. } => 2,
            _ => 3,
        });
        w.u8(u8::from(decls.names_clone(name)));
    }
    let mut targets: Vec<_> = (items.values())
        .filter(|(_, item)| matches!(item.data, ItemData::Struct { .. } | ItemData::Enum { .. }))
        .map(|(def, _)| *def)
        .collect();
    targets.sort_stable_by_key(|def| def.raw());
    targets.dedup();
    let derived: Vec<_> = decls.derived_of(&targets).collect();
    w.len_of(&derived);
    for (target, trait_) in derived {
        w.u32(target.raw());
        w.u32(trait_.raw());
        w.u32(decls.package_of(trait_).raw());
        w.str(decls.display_name(trait_));
    }
}

fn write_site(w: &mut Writer, site: Option<&MainSite>) {
    w.u8(u8::from(site.is_some()));
    let Some(site) = site else { return };
    w.u32(site.span.lo);
    w.u32(site.span.hi);
    w.u8(flags(&[
        site.public,
        site.entry_module,
        site.make_public_exact,
        site.entry,
        site.source_root,
    ]));
    w.u8(match site.role {
        Role::Lib => 0,
        Role::Exe => 1,
        Role::Test => 2,
        Role::Task => 3,
    });
}

impl AnalysisSink for Linter {
    fn requests(&self) -> Requests {
        [
            Requests::CHECKED,
            Requests::DERIVATIONS,
            Requests::MAIN_SITE,
            Requests::FETCHED_DEBUG,
        ]
        .into_iter()
        .fold(Requests::MODULE, Requests::union)
    }

    fn identity(&self) -> Hash128 {
        self.program
    }

    fn diagnostic_code(&self, name: &str) -> Option<Code> {
        Code::from_name(name)
    }

    fn module(&self, module: &Module<'_>, out: &mut DiagBuf) -> Result<(), String> {
        // ruled out: both are asked for (`requests`).
        let (Some(facts), Some(decls)) = (module.facts, module.decls) else {
            return Err(format!("no facts of `{}` for the linter", module.path));
        };
        let mut w = job(MODULE);
        w.str(module.src.text);
        write_facts(&mut w, facts);
        let uses = module.uses.iter().chain(&facts.uses);
        write_decls(&mut w, &module.src, decls, uses);
        write_site(&mut w, module.main_site.as_ref());
        self.find(w, module.src, out)
    }

    fn fetched_debug(
        &self,
        package: &str,
        span: Span,
        src: Src<'_>,
        out: &mut DiagBuf,
    ) -> Result<(), String> {
        let mut w = job(FETCHED);
        w.str(package);
        w.u32(span.lo);
        w.u32(span.hi);
        self.find(w, src, out)
    }
}

#[cfg(test)]
#[path = "linter_tests.rs"]
mod tests;
