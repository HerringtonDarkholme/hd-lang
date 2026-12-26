//! The front half of a run: its parses, the unit graph and its tasks, and
//! what a unit reaches. `interfaces`, `checks` and `order` hold the tasks of a
//! unit, of a module and of the package; `entries` holds the stored forms.

mod checks;
mod entries;
mod interfaces;
mod order;

use super::*;
pub(crate) use entries::*;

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
    /// holds what it decided, so `check_key` hashes it: one command's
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

    /// `UnitGraph`: schedules the run's tasks over the units the module
    /// graph grouped before the run ([`module_graph`]). An interface task
    /// waits for the interface tasks of the units its unit uses, so for its
    /// whole closure; a header check and a module's prep wait only for the
    /// interfaces they read directly and the fixed language providers.
    /// Provider closure is computed once; each check adds O(L) prerequisite
    /// edges for the L provider units, independent of program size. Other
    /// work is O(units + unit edges), plus kept REPL closure walks.
    ///
    /// Every task is added held, ranked by its critical path
    /// ([`Spawn::rank`], [`Self::task_cost`]), then released, so a long
    /// chain such as `std.http`'s check starts before short tasks that
    /// became ready earlier (#2631). A unit's tasks run near each other
    /// ([`Spawn::near`]): the thread that parsed its first module has the
    /// tree its interface is read from, and the one that built its
    /// interface has the build its modules are checked in.
    #[inline(never)]
    pub(crate) fn unit_graph(&self, sp: &dyn Spawn) {
        let g = &self.graph;
        let held = std::cell::RefCell::new(Vec::new());
        let add = |kind: TaskKind, deps: &[TaskId]| {
            let t = sp.add_held(kind, deps);
            held.borrow_mut().push(t);
            t
        };
        {
            // cost: module_graph already skimmed all modules in parallel.
            // Count those successes once, without a task and edge per file.
            let mut report = self.report_lock();
            report.stages.entry(Stage::Skim).or_default().ok += self.skim.len();
            report.ok(Stage::UnitGraph);
        }
        // `hd check FILE` checks only what FILE reaches (`Run::check_scope`).
        let _ = self.check_scope.set(self.check_scope());
        let checked = self.check_scope.get().and_then(Option::as_ref);
        let pr = add(TaskKind::PackageResult, &[]);
        // The earlier REPL inputs are the session's, read here: they get
        // no task, so a build's tasks do not grow with the session.
        let kept = self.kept.get_or_init(|| {
            (0..self.table.units.len())
                .map(|fi| self.read_kept(fi))
                .collect()
        });
        let nf = self.table.units.len();
        let mut built = vec![false; nf];
        for f in &g.order {
            built[f.idx()] = !kept[f.idx()] && self.builds(*f);
        }
        // Before any unit task: other runs building the same unit rows
        // wait here for this one's, or this one for theirs.
        self.rows
            .claim(&self.table, &built, |m| self.skim_of(m).file.source_hash);
        // Each parse a stage reads runs as its own task first: every
        // module analysis reports on (the supplied std always parses, so
        // analysis parses it only where a later stage reads it), and each
        // module of a built unit that no row says parses. A unit's
        // interface waits for its modules' parses, so a unit of many
        // modules (std's cycle through `std.cmp`) parses on every thread,
        // not inside its one interface task (#2627). Cost: one task per
        // module parsed, none for a module a row certifies.
        let supplied_std = self.package != "std";
        let parse_task: Vec<Option<TaskId>> = (self.table.modules.iter().enumerate())
            .map(|(m, module)| {
                let std =
                    supplied_std && usize::from(module.package) + 1 == self.table.packages.len();
                let read = built[module.unit.idx()]
                    && !self
                        .rows
                        .parsed(&self.table, m, self.skim_of(m).file.source_hash);
                ((self.analyze() && !std) || read).then(|| add(TaskKind::Parse(u32_of(m)), &[]))
            })
            .collect();
        let mut iface_task: Vec<Option<TaskId>> = vec![None; nf];
        // The tasks building `units`: a unit read from the session has no
        // task, so one that uses it waits for the tasks of its closure.
        let tasks_of = |units: &[UnitId], iface_task: &[Option<TaskId>]| {
            let mut deps: Vec<TaskId> = Vec::new();
            for &u in units {
                if kept[u.idx()] {
                    deps.extend(
                        self.closure(u)
                            .iter()
                            .filter_map(|c| iface_task[c as usize]),
                    );
                } else {
                    deps.extend(iface_task[u.idx()]);
                }
            }
            deps.sort_stable_by_key(|t| t.0);
            deps.dedup();
            deps
        };
        for &f in g.order.iter().filter(|f| built[f.idx()]) {
            let mut deps = tasks_of(&g.uses[f.idx()], &iface_task);
            let modules = &self.table.units[f.idx()].modules;
            deps.extend(modules.iter().filter_map(|m| parse_task[m.idx()]));
            let t = add(TaskKind::UnitIface(f.raw()), &deps);
            if let Some(parse) = modules.iter().find_map(|m| parse_task[m.idx()]) {
                sp.near(t, parse);
            }
            iface_task[f.idx()] = Some(t);
        }
        if self.metadata_only {
            // cost: the existing selected-interface tasks only; no body,
            // coherence, collection, emission or extra source traversal.
            let held = held.into_inner();
            sp.rank(&held, &|kind| self.task_cost(kind));
            for task in held {
                sp.release(task);
            }
            return;
        }
        let language_deps = tasks_of(self.language_units(), &iface_task);
        for &f in g.order.iter().filter(|f| built[f.idx()]) {
            let mut deps = language_deps.clone();
            deps.extend(iface_task[f.idx()]);
            let hc = add(TaskKind::HeaderCheck(f.raw()), &deps);
            if let Some(iface) = iface_task[f.idx()] {
                sp.near(hc, iface);
            }
            sp.edge(hc, pr);
        }
        // A program's collection crosses packages (`crates/hd_mono/DESIGN.md` §13.2): the
        // std modules its units reach are checked to TIR too. The
        // compiler roots `std.rt.entry`'s result functions after an entry
        // or a test case (`RT_SOURCE`), and the runtime that emitted code
        // calls, whatever the program uses.
        let mut starts: Vec<UnitId> = Vec::new();
        let program = matches!(self.goal, Goal::Program { .. } | Goal::Scenario { .. });
        let mut broken_paths: BTreeSet<usize> = BTreeSet::new();
        for (m, module) in self.table.modules.iter().enumerate() {
            // Declarations are skimmed even outside body reach. Retain
            // structural root and missing-module errors without parsing interfaces.
            // A built unit's HeaderCheck reports these itself.
            if program && module.package == 0 && !self.builds(module.unit) {
                let skim = self.skim_of(m);
                let missing = |r: &hd_project::UseRef| self.missing_module(r).is_some();
                if !skim.root_errors.is_empty() || skim.refs.iter().any(missing) {
                    broken_paths.insert(module.unit.idx());
                }
            }
            if module.package == 0 && self.builds_module(m) {
                starts.extend(self.module_units(m));
            }
        }
        for unit in broken_paths {
            let found = self.unit_use_diags(unit, unit_stage::UnitGoal::Paths);
            if let Some(found) = self.stage(Stage::HeaderCheck, found) {
                lock(&self.diags).append(&found);
            }
        }
        for rt in rt_roots(&self.table, self.checked(), self.report()) {
            starts.extend(self.module_units(rt.idx()));
        }
        // The engine's entry is a std module ([`Goal::Engine`]).
        if matches!(self.goal, Goal::Engine)
            && let Some(m) = self.table.module(ENGINE_MODULE)
        {
            starts.extend(self.module_units(m.idx()));
        }
        starts.extend_from_slice(self.language_units());
        let reached = self.reach_mask(starts);
        let mut prep_task: Vec<Option<TaskId>> = vec![None; self.table.modules.len()];
        for (m, module) in self.table.modules.iter().enumerate() {
            // `hd check` needs fetched bodies too, to report their `dbg`
            // references. Local and std dependency bodies remain deferred
            // until a program needs them.
            if (module.package != 0
                && (!reached[module.unit.idx()]
                    || (self.analyze() && !self.fetched[usize::from(module.package)])))
                || !self.builds_module(m)
                || kept[module.unit.idx()]
            {
                continue;
            }
            // In the test role, its `tests:` block's lowering and check
            // read the interfaces of the units it uses too.
            let mut deps = tasks_of(&self.module_units(m), &iface_task);
            deps.extend_from_slice(&language_deps);
            deps.sort_stable_by_key(|t| t.0);
            deps.dedup();
            let prep = add(TaskKind::ModulePrep(u32_of(m)), &deps);
            if let Some(iface) = iface_task[module.unit.idx()] {
                sp.near(prep, iface);
            }
            sp.edge(prep, pr);
            prep_task[m] = Some(prep);
        }
        let _ = checked;
        let _ = (self.prepared).set(prep_task.iter().map(Option::is_some).collect());
        // A REPL input's bodies read the earlier inputs' bindings from their
        // `check` entries: its `ModulePrep` waits for theirs to finish
        // checking and publishing. An edge from the input
        // just before is enough, since that one waits for the one before
        // it; an input read from the session has no task.
        let preps: Vec<TaskId> = self
            .repl_inputs()
            .sorted
            .iter()
            .filter_map(|&(_, m)| prep_task[m])
            .collect();
        for pair in preps.windows(2) {
            sp.edge(pair[0], pair[1]);
        }
        // Each input whose session holds `src/lib.hd` reads its bindings
        // the same way (`cli.repl.package.lib`).
        if let Some(lib) = self.lib_module().and_then(|l| prep_task[l]) {
            for &(_, m) in &self.repl_inputs().sorted {
                if let Some(prep) = prep_task[m].filter(|_| self.with_lib(m)) {
                    sp.edge(lib, prep);
                }
            }
        }
        let held = held.into_inner();
        sp.rank(&held, &|kind| self.task_cost(kind));
        for t in held {
            sp.release(t);
        }
    }

    /// A task's estimated work for [`Spawn::rank`], in units of 16 bytes
    /// of the source it reads, plus one. Per byte, measured over std on a
    /// cold build: a module's check costs about ten times its parse, and a
    /// unit's interface about twice and its header check about once the
    /// parse of its modules. Cost: one sum over a unit's modules.
    fn task_cost(&self, kind: TaskKind) -> u32 {
        let bytes = |m: usize| u64::from(self.skim_of(m).file.len);
        let unit = |f: u32| {
            let modules = &self.table.units[f as usize].modules;
            modules.iter().map(|m| bytes(m.idx())).sum::<u64>()
        };
        let work = match kind {
            TaskKind::Parse(m) => bytes(m as usize),
            TaskKind::UnitIface(f) => 2 * unit(f),
            TaskKind::HeaderCheck(f) => unit(f),
            TaskKind::ModulePrep(m) => 10 * bytes(m as usize),
            _ => 0,
        };
        u32::try_from(work / 16)
            .unwrap_or(u32::MAX)
            .saturating_add(1)
    }

    /// Shared reach of a unit, without a materialized closure vector.
    fn closure(&self, unit: UnitId) -> contexts::UnitSet {
        self.contexts.closure(&self.graph, [unit])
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

    /// Unit `f`'s [`Digest`]: `None` while a unit of its closure has no
    /// interface. Folded in post order with an explicit stack, so the
    /// depth of the unit graph never sets a native stack depth; each
    /// unit's digest is set once and shared. Cost: O(the units and edges
    /// not yet folded).
    fn digest(&self, f: UnitId) -> Option<Arc<Digest>> {
        if let Some(d) = self.digests[f.idx()].get() {
            return d.clone();
        }
        let mut seen: HashSet<UnitId> = HashSet::default();
        let mut stack = vec![(f, false)];
        seen.insert(f);
        while let Some((u, ready)) = stack.pop() {
            if self.digests[u.idx()].get().is_some() {
                continue;
            }
            let uses = &self.graph.uses[u.idx()];
            if !ready {
                stack.push((u, true));
                for &v in uses {
                    if self.digests[v.idx()].get().is_none() && seen.insert(v) {
                        stack.push((v, false));
                    }
                }
                continue;
            }
            let d = self.fold_digest(u, uses);
            let _ = self.digests[u.idx()].set(d);
        }
        self.digests[f.idx()].get().cloned().flatten()
    }

    /// Unit `u`'s digest over its own interface and the digests of `uses`,
    /// each set already.
    fn fold_digest(&self, u: UnitId, uses: &[UnitId]) -> Option<Arc<Digest>> {
        lock(&self.counters).key_steps += 1 + uses.len();
        let iface = self.iface_of(u)?;
        let mut deps: Vec<Arc<Digest>> = Vec::with_capacity(uses.len());
        let mut order: Vec<UnitId> = uses.iter().copied().filter(|v| *v != u).collect();
        order.sort_stable_by_key(|v| v.raw());
        order.dedup();
        for v in &order {
            deps.push(self.digests[v.idx()].get().cloned().flatten()?);
        }
        let mut deep = hd_base::StableHasher::new("closure-deep");
        deep.str(&self.table.units[u.idx()].path);
        deep.hash(iface.deep_hash);
        let mut visible = hd_base::StableHasher::new("closure-visible");
        visible.str(&self.table.units[u.idx()].path);
        visible.hash(iface.visible_hash);
        let mut names = hd_base::StableHasher::new("closure-names");
        names.hash(iface.names_hash);
        for d in &deps {
            deep.hash(d.deep);
            visible.hash(d.visible);
            names.hash(d.names);
        }
        let own = self.own_templates(u, &iface);
        let templates = match (
            own.is_empty(),
            deps.iter().find(|d| !d.templates.is_empty()),
        ) {
            (true, None) => Arc::from([]),
            (true, Some(only))
                if deps.iter().all(|d| {
                    d.templates.is_empty() || Arc::ptr_eq(&d.templates, &only.templates)
                }) =>
            {
                Arc::clone(&only.templates)
            }
            _ => {
                let mut all: Vec<UnitTemplate> = own.to_vec();
                for d in &deps {
                    all.extend(d.templates.iter().cloned());
                }
                all.sort_stable_by(|a, b| {
                    (&a.0, a.1.map(DefId::raw)).cmp(&(&b.0, b.1.map(DefId::raw)))
                });
                all.dedup();
                Arc::from(all)
            }
        };
        Some(Arc::new(Digest {
            deep: deep.finish(),
            visible: visible.finish(),
            names: names.finish(),
            templates,
        }))
    }

    /// The units `starts` reach, as a mask over the units: for the few
    /// whole-run scopes. Cost: O(units + the reached edges).
    fn reach_mask(&self, starts: impl IntoIterator<Item = UnitId>) -> Vec<bool> {
        let mut mask = vec![false; self.table.units.len()];
        let mut stack: Vec<UnitId> = Vec::new();
        for s in starts {
            if !std::mem::replace(&mut mask[s.idx()], true) {
                stack.push(s);
            }
        }
        while let Some(f) = stack.pop() {
            for &u in &self.graph.uses[f.idx()] {
                if !std::mem::replace(&mut mask[u.idx()], true) {
                    stack.push(u);
                }
            }
        }
        mask
    }

    /// The units module `m`'s check reads directly: its own, and in the
    /// test role the units of the modules its `tests:` block uses. A
    /// `tests:` block's use makes no edge (`module.cycle.test-code`), so
    /// only this widens to it.
    pub(crate) fn module_units(&self, m: usize) -> Vec<UnitId> {
        let mut units = vec![self.table.modules[m].unit];
        if self.role(m) == "test" {
            for u in &self.skim_of(m).test_uses {
                if let Some(t) = self.table.module_of_use(u) {
                    units.push(self.table.modules[t.idx()].unit);
                }
            }
        }
        units
    }

    /// The fixed implicit-provider context, shared by all checks.
    fn language_context(&self) -> &contexts::UnitSet {
        self.language_context.get_or_init(|| {
            self.contexts.closure(
                &self.graph,
                language_modules(&self.table)
                    .into_iter()
                    .map(|m| self.table.modules[m].unit),
            )
        })
    }

    /// The ordered provider slice for readers that still require one.
    fn language_units(&self) -> &[UnitId] {
        self.language_units.get_or_init(|| {
            self.language_context()
                .iter()
                .map(UnitId::from_raw)
                .collect()
        })
    }

    /// One key for the implicit interfaces every header and body can read.
    /// Cost: O(L) once for the provider closure; O(1) per checking key.
    fn language_key(&self) -> Option<Hash128> {
        *self.language_key.get_or_init(|| {
            let mut key = hd_base::StableHasher::new("language-providers");
            for &unit in self.language_units() {
                let iface = self.iface_of(unit)?;
                key.str(&self.table.units[unit.idx()].path);
                key.hash(iface.deep_hash);
                key.hash(iface.heads_hash);
                key.hash(iface.names_hash);
            }
            Some(key.finish())
        })
    }

    pub(crate) fn iface_of(&self, f: UnitId) -> Option<Arc<UnitIface>> {
        self.iface
            .get(f.idx())
            .and_then(|s| s.get())
            .cloned()
            .flatten()
    }

    /// The package key of a unit's package: the root's, or another
    /// package's identity, so two packages of one name never share an
    /// entry (`module.dep.identity`).
    fn package_key_of(&self, package: u16) -> Hash128 {
        if package == 0 {
            self.package_key
        } else {
            hd_cache::package_key(&self.table.identities[usize::from(package)])
        }
    }
}
