//! The front half of a run: its parses, and what a unit reaches. `graph`
//! follows the loop that says what to do next; `interfaces`, `checks` and
//! `order` hold the tasks of a unit, of a module and of the package; `entries`
//! holds the stored forms.

mod checks;
mod entries;
pub(crate) mod graph;
mod interfaces;
mod order;

use super::*;
pub(crate) use entries::*;
pub(crate) use graph::HeldIface;

impl Run<'_> {
    pub(crate) fn skim_of(&self, m: usize) -> &SkimOut {
        &self.skim[m]
    }

    /// The full parse, on demand (the "full parse if needed" of M1). Its
    /// diagnostics are the user's.
    fn parse_of(&self, m: usize) -> &Parse {
        self.parse[m].get_or_init(|| {
            // The parse the skim or a unit's job made of this text (#2625):
            // held from there to here, then owned by the module.
            let path = &self.table.sources[m].1;
            let syntax = match self.files.parse(m, &self.texts[m], path) {
                Ok(syntax) => syntax,
                Err(stop) => {
                    // A ported stage's bug: reported once, here, at the
                    // file; the file reads as holding nothing.
                    let stop = stop.at(Span {
                        file: FileId::from_raw(u32_of(m)),
                        lo: 0,
                        hi: 0,
                    });
                    self.report_lock().not_implemented(Stage::Parse, &stop.what);
                    self.stop(Stage::Parse, &stop);
                    lock(&self.counters)
                        .parsed
                        .push(self.table.modules[m].path.clone());
                    return Parse::stopped();
                }
            };
            let mut p = syntax.into_parse();
            p.tokens.intern_symbols(&self.texts[m], &self.syms);
            // A query reads the queried module as written, a line half
            // typed included: an item whose parse errors left its tree
            // whole (a delimiter left open, a member name missing after a
            // `.`) is checked for it (`cli.lsp.documents`). The run
            // reports nothing, and a module that does not parse is never
            // cached, so a check never sees the item.
            if self.queried(m) && !p.whole.is_empty() {
                let whole = std::mem::take(&mut p.whole);
                p.broken.retain(|n| !whole.contains(n));
            }
            {
                let mut c = lock(&self.counters);
                c.parsed.push(self.table.modules[m].path.clone());
                *c.tasks.entry("Parse").or_default() += 1;
            }
            if p.is_ok() {
                self.report_lock().ok(Stage::Parse);
            } else {
                let code = p.diagnostics[0].code.as_str();
                self.report_lock()
                    .not_implemented(Stage::Parse, &format!("full parser reports {code}"));
                let mut d = lock(&self.diags);
                for x in &p.diagnostics {
                    let span = Span {
                        file: FileId::from_raw(u32_of(m)),
                        ..x.primary
                    };
                    d.push(x.code, x.severity, span, &x.message);
                    for fix in &x.fixes {
                        // Parse spans are local to this module; the buffer
                        // already has fix columns for their remapped edits.
                        let edits: Vec<_> = fix
                            .edits
                            .iter()
                            .map(|(edit, text)| {
                                (
                                    Span {
                                        file: span.file,
                                        ..*edit
                                    },
                                    text.as_str(),
                                )
                            })
                            .collect();
                        d.add_fix(&fix.message, fix.safety, &edits);
                    }
                }
            }
            p
        })
    }

    pub(crate) fn src(&self, m: usize) -> Src<'_> {
        Src {
            parse: self.parse_of(m),
            text: &self.texts[m],
            file: FileId::from_raw(u32_of(m)),
        }
    }

    /// Whether module `m` of the root package is an entry module that the
    /// entry-point rules cover (`module.entry.private-main.lint`,
    /// `module.entry.parameters`): a root file other than the library
    /// root, an executable's module, or the file of a single-file program.
    pub(crate) fn entry_module(&self, m: usize) -> bool {
        if matches!(self.goal, Goal::Fixture { .. }) {
            return false;
        }
        let module = &self.table.modules[m];
        let single_file = self
            .table
            .sources
            .get(module.file.idx())
            .is_some_and(|(_, file)| hd_project::Root::of(file).0 == hd_project::Root::Flat);
        module.package == 0 && (module.entry || single_file)
    }

    /// What the check of module `m` reads of the program that this run
    /// starts.
    pub(crate) fn entering(&self, m: usize) -> unit_stage::Entering {
        let module = &self.table.modules[m];
        let prints = self.printed_module(&module.path);
        unit_stage::Entering {
            runs: self.runs_entry_behavior(m),
            module: self.entry_module(m) && module.role != Role::Test,
            prints: (prints != module.path).then_some(prints),
            file: self.table.files[m].clone(),
        }
    }

    /// The full paths of a fixture's modules, made once per run, as each
    /// module of the package asks for its own; none for another goal.
    pub(crate) fn fixture_modules(&self) -> &HashSet<String> {
        self.fixture_modules.get_or_init(|| {
            let Goal::Fixture { modules } = &self.goal else {
                return HashSet::default();
            };
            let package = hd_project::package_ident(&self.package);
            modules.iter().map(|m| format!("{package}.{m}")).collect()
        })
    }

    /// Whether module `m` runs in its entry context in this run. A script
    /// may use the default profile's row (`module.init.script-profile`);
    /// an entry with `main` still has requirement-free initialization
    /// (`module.init.requirement-free.non-script`) but keeps its row-free
    /// `block_on` permission (`module.init.entry.row-free-block-on`). Every
    /// REPL input runs in an entry context too. `hd check` checks each entry module
    /// as running it does: a single-file program as `hd FILE` runs it
    /// (`cli.package.no-root`, `cli.file.check-test`), and the executables
    /// and tasks as `hd run` does (`cli.check.default`, `cli.check.all`).
    /// A test run runs no entry behavior (`module.init.tests.no-entry`),
    /// so neither a test build nor `hd check --tests` on a module with a
    /// `tests:` block, which it checks as a test run does, gives one.
    ///
    /// The answer depends on the goal, and the module's `check` entry
    /// holds what it decided, so its key reads it: one command's
    /// entry never answers another's.
    fn runs_entry_behavior(&self, m: usize) -> bool {
        if self.repl_number(m).is_some() {
            return true;
        }
        let module = &self.table.modules[m];
        if module.package != 0 {
            return false;
        }
        match &self.goal {
            Goal::Program { entry } | Goal::Scenario { entry, .. } => {
                module.path == format!("{}.{entry}", hd_project::package_ident(&self.package))
            }
            Goal::Fixture { .. } => self.fixture_modules().contains(&module.path),
            Goal::Tests { .. } | Goal::ReplInput { .. } | Goal::Engine => false,
            Goal::Analyze => self.entry_module(m) && module.role != Role::Test,
            Goal::CheckTests => {
                self.entry_module(m)
                    && module.role != Role::Test
                    && !self.skim_of(m).file.has_tests_block
            }
        }
    }

    /// Shared reach of a unit, without a materialized closure vector.
    fn closure(&self, unit: UnitId) -> contexts::UnitSet {
        self.reached_by([unit])
    }

    /// Whether the uses of unit `from` lead to unit `to`, whose interface is
    /// then built before `from`'s. Any other may be built by now or not, so
    /// `from` never reads it. Cost: one lookup, once `from`'s closure is
    /// made.
    fn leads_to(&self, from: UnitId, to: UnitId) -> bool {
        self.closure(from).contains(to.raw())
    }

    /// Whether a job of unit `from` that reads `reads` may open unit `to`.
    fn may_read(&self, from: UnitId, reads: Reads, to: UnitId) -> bool {
        match reads {
            Reads::Uses => self.leads_to(from, to),
            Reads::Module(m) => {
                let units = self.module_units(m);
                units.into_iter().any(|unit| self.leads_to(unit, to))
                    || self.language_context().contains(to.raw())
            }
            Reads::Every => true,
        }
    }

    /// The units module `m`'s check reads directly: its own, and in the
    /// test role the units of the modules its `tests:` block uses. A
    /// `tests:` block's use makes no edge (`module.cycle.test-code`), so
    /// only this widens to it.
    pub(crate) fn module_units(&self, m: usize) -> Vec<UnitId> {
        let mut units = vec![self.table.modules[m].unit];
        if self.role(m) == "test" {
            let uses = self.skim_of(m).names.tests.iter();
            units.extend(uses.map(|t| self.table.modules[t.idx()].unit));
        }
        units
    }

    /// The fixed implicit-provider context, shared by all checks.
    fn language_context(&self) -> &contexts::UnitSet {
        self.language_context.get_or_init(|| {
            let modules = language_modules(&self.table).into_iter();
            self.reached_by(modules.map(|m| self.table.modules[m].unit))
        })
    }

    /// The units that `starts` reach.
    fn reached_by(&self, starts: impl IntoIterator<Item = UnitId>) -> contexts::UnitSet {
        let own = |u| contexts::Reach {
            all: contexts::UnitSet::singleton(u),
            ..contexts::Reach::default()
        };
        self.contexts.of(&self.graph, starts, own).all
    }

    /// What the checks of `starts` read: the units they reach and those that
    /// every module reads, whose interfaces are all there.
    pub(crate) fn view(&self, starts: impl IntoIterator<Item = UnitId>) -> contexts::View<'_, '_> {
        let loose = |u: u32| {
            self.held(UnitId::from_raw(u))
                .is_some_and(|held| held.loose)
        };
        let language = self.language_reach.get_or_init(|| {
            let all = self.language_context().clone();
            let loose = all.iter().filter(|u| loose(*u));
            contexts::Reach {
                loose: loose.fold(contexts::UnitSet::default(), |s, u| {
                    s.union(&contexts::UnitSet::singleton(u))
                }),
                all,
            }
        });
        let own = |u| {
            work::context_item_step();
            let one = contexts::UnitSet::singleton(u);
            contexts::Reach {
                loose: if loose(u) {
                    language.loose.union(&one)
                } else {
                    language.loose.clone()
                },
                all: language.all.union(&one),
            }
        };
        contexts::View {
            run: self,
            reach: self.views.of(&self.graph, starts, own),
        }
    }
}
