//! `Body(m)` of a module that the check stage checked whole
//! (`crates/hd_tir/DESIGN.md` §4.13.1 "The Check Stage Frame"): what the
//! driver keeps of a module is read from the stage's frame, and nothing is
//! checked beside it.

use hd_base::{DefId, Hash128, HashMap, SliceSort as _, Span, Stage, StageResult};
use hd_check::crossing::{Reach, ReachRoot};
use hd_check::init::{InitFacts, InitSummary, InputBinding, StmtSummary};
use hd_check::ported::{Hosts, Ported, Summary};
use hd_check::results::Inferred;
use hd_diag::{Code, DiagBuf};
use hd_project::{Role, Root};
use hd_resolve::{Lookup, ModOut, Src};

use crate::{BodyOut, Run, lock};

impl Run<'_> {
    /// Whether what the stage gave of module `m` is all that the run asks of
    /// it. The stage notes no written names and no completion's members
    /// ([`Self::stage_notes`]).
    pub(crate) fn takes_whole(&self, m: usize, given: &Ported) -> bool {
        given.whole() && !self.probing(m) && !self.records_uses(m)
    }

    /// [`Self::body`] of module `m`, which the stage checked whole. Cost: one
    /// decode of each body and of what the module's summary says.
    pub(crate) fn body_given(
        &self,
        m: usize,
        given: &Ported,
        lowered: &ModOut,
    ) -> StageResult<BodyOut> {
        let module = &self.table.modules[m];
        let names = self.names();
        let src = self.src(m);
        let mut diags = DiagBuf::default();
        // The errors of its `tests:` block's uses and headers, which no unit
        // interface reports.
        diags.append(&lowered.test_diags);
        self.tests_blocks(m, &src, &mut diags);
        let whole = given.module(&names, (&module.path, &src), self.verify_tir, &mut diags)?;
        let mut inferred = given.summary().inferred.clone();
        if let Some(hosts) = given.hosts() {
            inferred.extend(self.host_findings(hosts, &mut diags));
        }
        let mut bodies = whole.bodies;
        bodies.extend(whole.derived.bodies);
        {
            let mut report = self.report_lock();
            report.body_ok += bodies.len();
            report.ok(Stage::Body);
        }
        if !whole.regs.is_empty() {
            let _ = self.tests[m].set((whole.cases, whole.regs));
        }
        let renders = bodies.iter().any(|b| self.renders_tir(&names.path(b.item)));
        let lints = !diags.has_errors() && self.lint_runs(m);
        if renders || lints {
            self.with_lookup(m, lowered, |lookup| {
                if renders {
                    self.note_tir(lookup, &bodies);
                }
                if lints {
                    let of = crate::analysis::Linted {
                        src,
                        names,
                        scope: &lowered.scope,
                        lookup,
                        facts: given.noted(),
                        blocks: &lowered.blocks,
                        uses: &lowered.uses,
                    };
                    self.lint_module(m, &of);
                }
            });
        }
        let summary = given.summary();
        // A later REPL input may assign a binding of this one, or of
        // `src/lib.hd` (`cli.repl.package.lib`).
        let shared = self.repl_number(m).is_some() || self.lib_module() == Some(m);
        let span = |(lo, hi): (u32, u32)| Span {
            file: module.file,
            lo,
            hi,
        };
        Ok(BodyOut {
            bodies,
            configured: whole.configured,
            diags,
            derived: whole.derived.items,
            inferred,
            summary: self.init_summary(m, summary, shared),
            dbg: (summary.dbg.iter())
                .map(|&(at, call)| hd_check::DbgRef {
                    span: span(at),
                    call,
                })
                .collect(),
            bindings: if shared {
                (summary.bindings.iter())
                    .map(|b| InputBinding {
                        def: b.def,
                        ty: b.ty,
                        short: b.short(),
                        mutable: b.mutable(),
                    })
                    .collect()
            } else {
                Vec::new()
            },
            generic_edges: Vec::new(),
            growth: given.growth().clone(),
            reach: self.reach_of(summary, span),
        })
    }

    /// What the stage's check of the module's host capability traits found
    /// beside the module's own errors: reports what is wrong with another
    /// module's traits, and gives what the methods lend.
    pub(crate) fn host_findings(&self, hosts: &Hosts, diags: &mut DiagBuf) -> Vec<Inferred> {
        for (def, slot, code, message) in &hosts.elsewhere {
            diags.error(*code, self.item_span(*def, *slot), message);
        }
        hosts.lent.clone()
    }

    /// What `InitOrder` reads of module `m`, whose summary is `of`
    /// (`hd_check::init::summary`). A module cycle never leaves its unit
    /// (`module.init.use-graph`), so a call out of it is left out. `shared`
    /// says that a later input may assign its `let` bindings, so none is
    /// constant. Cost: what the summary holds.
    fn init_summary(&self, m: usize, of: &Summary, shared: bool) -> InitSummary {
        let names = self.names();
        let unit = Some(self.table.modules[m].unit);
        let within = |facts: &InitFacts| InitFacts {
            reads: facts.reads.clone(),
            calls: (facts.calls.iter().copied())
                .filter(|d| self.item_unit(*d) == unit)
                .collect(),
            dispatch: facts.dispatch.clone(),
            writes: hd_base::HashSet::default(),
        };
        let mut out = InitSummary {
            stmts: (of.stmts.iter())
                .map(|s| StmtSummary {
                    facts: within(&s.facts),
                    ..s.clone()
                })
                .collect(),
            globals: (of.bindings.iter())
                .filter(|b| !b.constant())
                .map(|b| (b.def, b.stmt))
                .collect(),
            constants: (of.bindings.iter())
                .filter(|b| !b.mutable() && (b.short() || (!shared && !b.written())))
                .map(|b| b.def)
                .collect(),
            fns: (of.fns.iter())
                .map(|(d, facts)| (*d, within(facts)))
                .filter(|(_, f)| {
                    !f.reads.is_empty() || !f.calls.is_empty() || !f.dispatch.is_empty()
                })
                .collect(),
            dispatch: of.answers.clone(),
        };
        out.constants.sort_stable_by_cached_key(|d| names.path(*d));
        out.fns.sort_stable_by_cached_key(|(d, _)| names.path(*d));
        out.dispatch
            .sort_stable_by_cached_key(|(d, _)| names.path(*d));
        out
    }

    /// A module's part of the package's reach graph (`fn.crossing.global`,
    /// `hd_check::crossing::summary`), whose summary is `of`. Cost: what the
    /// summary holds.
    fn reach_of(&self, of: &Summary, span: impl Fn((u32, u32)) -> Span) -> Reach {
        let names = self.names();
        let hash = |d: DefId| names.path_hash(d);
        let answers: HashMap<DefId, &[DefId]> = (of.answers.iter())
            .filter(|(_, methods)| !methods.is_empty())
            .map(|(key, methods)| (*key, methods.as_slice()))
            .collect();
        let edges = |f: &InitFacts| -> (Vec<Hash128>, Vec<Hash128>) {
            let mut reads: Vec<Hash128> = f.reads.iter().map(|d| hash(*d)).collect();
            // What a body dispatches on is a node of its own, listed once
            // below with its methods.
            let mut calls: Vec<Hash128> = (f.calls.iter())
                .chain(f.dispatch.iter().filter(|key| answers.contains_key(*key)))
                .map(|d| hash(*d))
                .collect();
            reads.sort_stable();
            calls.sort_stable();
            calls.dedup();
            (reads, calls)
        };
        let mut bad: Vec<(Hash128, u8)> = (of.bindings.iter())
            .map(|b| {
                let assigned = u8::from(!b.short());
                (hash(b.def), assigned | (u8::from(b.unshared()) << 1))
            })
            .filter(|&(_, why)| why != 0)
            .collect();
        bad.sort_stable();
        let mut bodies: Vec<(Hash128, Vec<Hash128>, Vec<Hash128>)> = (of.fns.iter())
            .map(|(d, f)| {
                let (reads, calls) = edges(f);
                (hash(*d), reads, calls)
            })
            .filter(|(_, reads, calls)| !reads.is_empty() || !calls.is_empty())
            .collect();
        bodies.extend(answers.iter().map(|(key, methods)| {
            let mut calls: Vec<Hash128> = methods.iter().map(|d| hash(*d)).collect();
            calls.sort_stable();
            (hash(*key), Vec::new(), calls)
        }));
        bodies.sort_stable();
        let roots = (of.roots.iter())
            .map(|(at, send, f)| {
                let (reads, callees) = edges(f);
                ReachRoot {
                    reads,
                    callees,
                    send: *send,
                    span: span(*at),
                }
            })
            .collect();
        Reach { bad, bodies, roots }
    }

    /// Reports the generic calls that grow without end around a cycle of
    /// several modules (`types.generic.polymorphic-recursion`). The stage
    /// judged a unit of one module with its bodies. The verdict is of the
    /// modules' parts, cache hits included, and is never cached under one
    /// module's key. Cost: nothing for a unit without a growing call; else
    /// one walk over the unit's generic calls.
    pub(crate) fn growing_calls(&self) {
        for unit in &self.table.units {
            let parts: Vec<_> = (unit.modules.iter())
                .map(|m| m.idx())
                .filter(|&m| self.table.modules[m].package == 0 && self.builds_module(m))
                .filter_map(|m| Some((m, &self.check[m].get()?.as_ref()?.growth)))
                .filter(|(_, growth)| !growth.part.is_empty())
                .collect();
            if parts.iter().all(|(_, growth)| growth.calls.is_empty()) {
                continue;
            }
            let bytes: Vec<&[u8]> = parts.iter().map(|(_, g)| g.part.as_slice()).collect();
            let found = match self.files.stages.growing_calls(&bytes) {
                Ok(found) => found,
                Err(e) => {
                    self.stage::<()>(Stage::PackageResult, Err(e));
                    return;
                }
            };
            let mut diags = lock(&self.diags);
            // A module with a `tests:` block is judged alone too.
            let told: hd_base::HashSet<_> = (diags.code.iter().zip(&diags.primary))
                .filter(|(code, _)| **code == Code::InstantiationTooDeep)
                .map(|(_, at)| (at.file, at.lo, at.hi))
                .collect();
            for (part, call, message) in found {
                let Some((m, growth)) = parts.get(part) else {
                    continue;
                };
                let Some(&(lo, hi)) = growth.calls.get(call) else {
                    continue;
                };
                let file = self.table.modules[*m].file;
                let at = Span { file, lo, hi };
                if !told.contains(&(at.file, at.lo, at.hi)) {
                    diags.error(Code::InstantiationTooDeep, at, &message);
                }
            }
        }
    }

    /// The errors of the `tests:` blocks of module `m`, each block at most
    /// one: `module.test.no-tests-block`, in a test module or an integration
    /// test, and `grammar.tests.once`, for a file's second and later ones.
    /// An integration test is any module under the test root
    /// (`module.test.integration`), at any depth; a test module is a `_test`
    /// file beside the code it tests. Cost: one pass over the file's items.
    pub(crate) fn tests_blocks(&self, m: usize, src: &Src<'_>, diags: &mut DiagBuf) {
        let blocks = (src.root().children())
            .filter(|c| c.kind() == hd_syntax::SyntaxKind::TestsBlock)
            .map(|b| src.span(b));
        for (i, block) in blocks.enumerate() {
            if self.table.modules[m].role == Role::Test {
                diags.error(
                    Code::MisplacedTestsBlock,
                    block,
                    if Root::of(&self.table.files[m]).0 == Root::Test {
                        "an integration test module holds its test cases at top level; it has no `tests:` block"
                    } else {
                        "a test module holds its test cases at top level; it has no `tests:` block"
                    },
                );
            } else if i > 0 {
                diags.error(
                    Code::DuplicateTestsBlock,
                    block,
                    "a file has at most one `tests:` block",
                );
            }
        }
    }

    /// Calls `with` with the names that the code of module `m` sees.
    fn with_lookup(&self, m: usize, lowered: &ModOut, with: impl FnOnce(&Lookup<'_>)) {
        // ruled out: the module's units were there when its bodies were
        // asked for.
        let Some(context) = self.check_view(self.module_units(m)) else {
            return;
        };
        let lib = self.with_lib(m).then(|| self.lib_scope()).flatten();
        let own: Vec<_> = (lowered.items.iter())
            .chain(lib.iter().flat_map(|lib| &lib.private))
            .cloned()
            .collect();
        with(&Lookup::new(
            &own,
            &context,
            &self.iface_index,
            hd_resolve::iface::ImportHints::Lazy(self),
        ));
    }

    /// Keeps the rendered text of each of `bodies` that the run asks for.
    fn note_tir(&self, lookup: &Lookup<'_>, bodies: &[hd_tir::Body]) {
        let names = self.names();
        let field_names = |t: hd_types::Ty, k: u32| -> Option<(String, hd_types::Ty)> {
            let (def, types) = names.pool.adt(t)?;
            let hd_resolve::ItemData::Struct(fields, _) = &lookup.item(def)?.data else {
                return None;
            };
            let field = fields.get(k as usize)?;
            let args = names.pool.list_items(types);
            let ty = names.pool.subst_owner(field.ty, def, args);
            Some((names.text(field.name).to_owned(), ty))
        };
        for b in bodies {
            let path = names.path(b.item);
            if self.renders_tir(&path) {
                lock(&self.tir_text).insert(path, hd_check::render(&names, b, &field_names));
            }
        }
    }
}
