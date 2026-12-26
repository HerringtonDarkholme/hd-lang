//! The checks of a module: its key, its bodies, its `check` entry, and the
//! package's result over all of them.

use super::{
    Arc, BuildProfile, CheckInput, CheckOut, CheckOutput, CheckedModule, Code, DiagBuf, EntryKind,
    ExtTask, FileId, Goal, Hash128, HashMap, Item, Lines, ModuleId, Mutex, NotImplemented,
    OwnerMap, Plans, Reader, Reads, Role, Run, Span, Spawn, Stage, TaskId, TaskKind, UnitId,
    UnitImpls, decode_regs, diag_rows, join_sections, joint, lock, parse_key, selfhost, u32_of,
    unit_stage,
};
use hd_types::wire::Tables;

impl Run<'_> {
    /// A module's cache claim covers its complete check and put on this
    /// worker. Yielding between preparation, bodies and that put lets it
    /// wait for another module while holding this one's claim (#1981).
    /// Modules still run in parallel, as do independent bodies within one.
    /// Returns Body/Finish time to exclude from Prep's stage attribution, and
    /// the length of the row that the run holds now, if it made one.
    pub(crate) fn module_prep(&self, mi: usize) -> (u64, Option<usize>) {
        // ruled out: the loop gives the key with the job.
        let Some((key, row)) = self.looping.checks[mi].get().cloned() else {
            return (0, None);
        };
        lock(&self.counters)
            .check_keys
            .insert(self.table.modules[mi].path.clone(), key);
        // A module whose key and text match its row takes the row and reads
        // no entry ([`Self::record_row`]).
        let set = usize::from(self.table.modules[mi].package) * 2;
        let row = row.and_then(|at| self.rows.check(set, &at));
        // A module that does not parse is checked every run, its broken
        // declarations left out (`grammar.recovery.item`), and never
        // stored: the key ignores comments and blank lines, which can
        // still break the parse (a detached documentation comment), so a
        // warm run reports what a clean one does (#310).
        let parses = self.parses(mi);
        if self.stop_source_error() {
            return (0, None);
        }
        // Typed analysis facts are deliberately off-band, not persisted in Check
        // entries. Recheck selected root bodies on a Lint miss; dependencies keep
        // ordinary cache hits, and a Lint hit skips the analysis walk entirely.
        let cached_analysis = if parses {
            self.lint_cached(mi, key)
        } else {
            None
        };
        let analysis_missing = cached_analysis.is_none() && self.lint_runs(mi);
        // The map of a module's names is independent of the check entry.
        // Parse errors can depend on trivia that the check key omits, so
        // never cache them.
        let maps = parses && self.asked_of(mi) == Some(unit_stage::Notes::Names);
        if maps
            && let Some(parts) = self.lookup(EntryKind::Uses, key)
            && let [map] = &parts[..]
        {
            let _ = self.told[mi].set(map.to_vec());
        }
        let asked = self.asked_of(mi).is_some();
        let (cached, _owed) = if !parses || analysis_missing || self.renders_module(mi) || asked {
            (None, None)
        } else if let Some(sections) = row {
            (Some((sections, CheckInput::Row)), None)
        } else {
            match self.lookup_owed(EntryKind::Check, key) {
                Ok(sections) => (Some((sections, CheckInput::Fetched)), None),
                Err(owed) => (None, Some(owed)),
            }
        };
        if let Some((sections, entry)) = cached {
            if let Some(findings) = cached_analysis {
                self.lint_keep(mi, findings);
            }
            self.report_lock().ok(Stage::ModulePrep);
            return (0, self.read_check(mi, &sections, entry));
        }
        if self.stop_source_error() {
            return (0, None);
        }
        self.report_lock().ok(Stage::ModulePrep);
        // Preserve stage attribution although these stages no longer
        // need scheduler nodes. The caller excludes their time from Prep.
        let t0 = self.host.clock.now_ns();
        let given = self.check_module(mi);
        if maps
            && asked
            && let Some(map) = self.told[mi].get()
        {
            self.put(EntryKind::Uses, key, &[map]);
        }
        let t1 = self.host.clock.now_ns();
        // Publish under the key we looked up. Its inputs are frozen
        // before ModulePrep, so avoid walking the module's uses twice.
        let len = if let Some(given) = given {
            self.module_finish(mi, key, given)
        } else {
            self.blocked(Stage::ModuleFinish);
            let _ = self.check[mi].set(None);
            None
        };
        let t2 = self.host.clock.now_ns();
        let body_ns = t1.saturating_sub(t0);
        let finish_ns = t2.saturating_sub(t1);
        let mut counters = lock(&self.counters);
        *counters.stage_ns.entry("Body").or_default() += body_ns;
        *counters.stage_ns.entry("ModuleFinish").or_default() += finish_ns;
        (body_ns.saturating_add(finish_ns), len)
    }

    /// Whether the module's bytes parse without a diagnostic: its row or a
    /// `parse` entry says so, else the parse runs and a clean one is
    /// recorded.
    pub(crate) fn parses(&self, m: usize) -> bool {
        if let Some(clean) = self.clean[m].get() {
            return *clean;
        }
        let vouched = (self.looping.about.get()).is_some_and(|about| about.parsed[m]);
        // A rejected parse has no entry.
        let rejected = self.parse[m].get().is_some_and(|parsed| !parsed.is_ok());
        let clean = vouched || !rejected && self.stored_parse(m);
        let _ = self.clean[m].set(clean);
        clean
    }

    /// Whether a `parse` entry, or else the parse, says that module `m`'s file
    /// parses. The entry of a clean one is there afterwards.
    fn stored_parse(&self, m: usize) -> bool {
        let key = parse_key(self.toolchain, self.skim_of(m).file.source_hash);
        if self.lookup(EntryKind::Parse, key).is_some() {
            return true;
        }
        let ok = self.parse_of(m).is_ok();
        if ok {
            self.put(EntryKind::Parse, key, &[]);
        } else {
            // Parse entries certify a clean parse. A rejected source has
            // nothing to publish, so its claim must end with the parse.
            self.host.store.abandon(EntryKind::Parse, &key);
        }
        ok
    }

    /// The module's code lines, which place the `check` entry's positions.
    pub(crate) fn lines(&self, m: usize) -> Lines<'_> {
        Lines {
            starts: &self.skim_of(m).file.code_lines,
            len: self.skim_of(m).file.len,
        }
    }

    /// Which unit declares what: every module's path node.
    pub(crate) fn owners(&self) -> &OwnerMap {
        self.owners.get_or_init(|| {
            let names = self.names();
            let mut o = OwnerMap::default();
            for m in &self.table.modules {
                o.insert(names.module(&m.path), m.unit);
            }
            o
        })
    }

    /// A unit's impls, frozen with its interface (`docs/compiler/type-checking.md` (trait solver) §3.2,
    /// §3.3); `None` when the interface was not built.
    pub(crate) fn unit_impls(&self, f: UnitId) -> Option<&UnitImpls> {
        self.unit_impls[f.idx()]
            .get_or_init(|| {
                let iface = self.iface_of(f)?;
                // Only the impls' records are read (#213).
                let impls: Vec<&Item> = iface.items.impls().collect();
                let table = hd_iface::impl_table(&self.names(), &impls);
                let fi = UnitImpls::new(f, table, self.pool.types(), &self.paths, self.owners());
                lock(&self.counters).view_units += 1;
                Some(Arc::new(fi))
            })
            .as_deref()
    }

    /// What the check stage gave of module `m`. Each module has its own call,
    /// so a unit of many is checked by as many threads as are free; those
    /// that must be checked together ([`Self::checked_together`]) have one,
    /// on the first that asks: a module that waits here for another's call
    /// runs nothing meanwhile, and the call waits on no other task.
    pub(crate) fn given(&self, m: usize) -> Result<CheckedModule, NotImplemented> {
        let fi = self.table.modules[m].unit.idx();
        let unit = &self.table.units[fi];
        let alone = [ModuleId::from_raw(u32_of(m))];
        let with_tests = self.checked_with_tests(m);
        let mut modules = self.checked_together(fi);
        // The modules of a unit do not see each other's `tests:` blocks, so
        // one with a block is checked alone.
        if with_tests || !modules.contains(&alone[0]) {
            modules = &alone;
        }
        let given = self.given[modules[0].idx()].get_or_init(|| {
            let asks: Vec<_> = modules
                .iter()
                .map(|m| self.stage_asks(m.idx(), with_tests))
                .collect();
            let goal = unit_stage::UnitGoal::Bodies;
            let job = self.modules_job(fi, modules, goal, with_tests, &asks);
            self.checking((fi, m), |instance, serve| {
                instance.check(&self.names(), (unit.path.as_str(), &asks), job, serve)
            })
            .map(|given| given.into_iter().map(|m| Mutex::new(Some(m))).collect())
        });
        match given {
            Ok(given) => {
                // ruled out: the job was for `m`, whose one check asks here.
                let at = modules.iter().position(|x| x.idx() == m);
                at.and_then(|k| lock(given.get(k)?).take()).ok_or_else(|| {
                    let what = format!("the front stage left out module {m}");
                    NotImplemented::bug(Stage::Body, what)
                })
            }
            Err(e) => Err(e.clone()),
        }
    }

    /// The modules of unit `fi` that one job checks: the files of one path,
    /// which are one module to the stage (`module.path.no-root-mod`).
    fn checked_together(&self, fi: usize) -> &[ModuleId] {
        self.together[fi].get_or_init(|| {
            let modules = &self.table.units[fi].modules;
            if modules.len() < 2 {
                return Vec::new();
            }
            let path = |m: &ModuleId| self.table.modules[m.idx()].path.as_str();
            let mut files: HashMap<&str, usize> = HashMap::default();
            for m in modules {
                *files.entry(path(m)).or_default() += 1;
            }
            (modules.iter().copied())
                .filter(|m| files[path(m)] > 1 && !self.checked_with_tests(m.idx()))
                .collect()
        })
    }

    /// `run` in the instance unit `fi` belongs to, for a job of module `m` of
    /// it that checks bodies: the unit has what the module's `tests:` block
    /// uses.
    fn checking<R>(
        &self,
        (fi, m): (usize, usize),
        run: impl FnOnce(
            &mut selfhost::Held<'_>,
            &mut dyn FnMut(&[u8]) -> Vec<u8>,
        ) -> Result<R, NotImplemented>,
    ) -> Result<R, NotImplemented> {
        let unit = &self.table.units[fi];
        let path = &unit.path;
        let near = self.files.parsed_by(m);
        let mut instance = self.files.stages.hold(Some(unit.id), near)?;
        let reads = (fi, Reads::Every);
        self.answering(reads, &mut instance, &mut |_, _| {}, |instance, serve| {
            let mut serve =
                |request: &[u8]| match str::from_utf8(request).ok().and_then(|r| r.split_once(' '))
                {
                    Some((question @ ("universe" | "closure"), key)) if key == path => self
                        .closure_answer(question, self.module_units(m))
                        .into_bytes(),
                    _ => serve(request),
                };
            run(instance, &mut serve)
        })
    }

    /// The member steps of the templates that module `m` declares
    /// (`docs/compiler/type-checking.md` (trait solver) §3.9), which one job of the
    /// front stage checks, over what the module's unit uses. No step depends
    /// on another template's plan. One whose body has an error, which its
    /// module reports, has no plan.
    pub(crate) fn template_plans(&self, m: usize) -> Plans {
        let module = &self.table.modules[m];
        let fi = module.unit.idx();
        let only = [ModuleId::from_raw(u32_of(m))];
        let job = self.modules_job(fi, &only, unit_stage::UnitGoal::Plans, false, &[]);
        let given = self.checking((fi, m), |instance, serve| {
            instance.plans(&self.names(), &module.path, job, serve)
        });
        (self.stage(Stage::Body, given)).map_or_default(|plans| plans.into_iter().collect())
    }

    /// Whether the check stage checks module `m` alone, with its `tests:`
    /// block (`names.tests.module-items`).
    fn checked_with_tests(&self, m: usize) -> bool {
        self.role(m) == "test" && self.skim_of(m).file.has_tests_block
    }

    /// What the job for the bodies of module `m` asks of it, with its
    /// `tests:` block or without.
    fn stage_asks(&self, m: usize, with_tests: bool) -> unit_stage::Checking {
        // A test module registers its cases at its top level, in every role.
        let registers = with_tests || self.table.modules[m].role == Role::Test;
        let names = self.names();
        let binds = if registers {
            self.runner_keys(m)
                .into_iter()
                .map(|def| (names.module_of(def), names.display_name(def).to_owned()))
                .collect()
        } else {
            Vec::new()
        };
        unit_stage::Checking {
            file: FileId::from_raw(u32_of(m)),
            notes: self.stage_notes(m),
            binds,
            verify: self.verify_tir,
            whole: self.renders_module(m),
            // `src/lib.hd`'s are seen by every input whose session holds it
            // (`cli.repl.package.lib`).
            lasting: self.repl_number(m).is_some() || self.lib_module() == Some(m),
        }
    }

    /// The units of a question about what `units` reach
    /// ([`Self::unit_answer`]): those whose implementations neither their trait
    /// nor their type leads to (`universe`), or all (`closure`).
    pub(crate) fn closure_answer(
        &self,
        question: &str,
        units: impl IntoIterator<Item = UnitId>,
    ) -> String {
        let reach = self.view(units).reach;
        let found = if question == "universe" {
            &reach.loose
        } else {
            &reach.all
        };
        let paths: Vec<_> = (found.iter())
            .map(|u| self.table.units[u as usize].path.as_str())
            .collect();
        paths.join(",")
    }

    /// The facts of module `m` that its check stage notes.
    fn stage_notes(&self, m: usize) -> unit_stage::Notes {
        use unit_stage::Notes;
        if let Some(asked) = self.asked_of(m) {
            asked
        } else if self.collect_checked_facts(m) {
            Notes::Lints
        } else {
            Notes::None
        }
    }

    /// `ModuleFinish(m)`: stores the `check` entry that hd's checker made
    /// (`selfhost/src/check/kept.hd` has its sections) and, for an analysis
    /// run, the module's separate policy-free `lint` entry; and reads the
    /// entry as a warm run does.
    fn module_finish(&self, m: usize, key: Hash128, given: CheckedModule) -> Option<usize> {
        // Invariant 3 (`crates/hd_tir/DESIGN.md` §4.13.11): `Hole` and
        // `Poison` only where something reported an error. The error may
        // be another unit's, whose `HeaderCheck` can finish after this
        // module, so with none yet `PackageResult` decides
        // ([`Run::settle_poison`]). The entry is not stored: a stored one
        // would hide a compiler bug from the next run.
        let unexplained = given.poisoned.filter(|_| !lock(&self.diags).has_errors());
        let parses = self.parses(m) && unexplained.is_none();
        if let Some(path) = unexplained {
            lock(&self.unexplained_poison).get_or_insert(path);
        }
        if parses {
            let parts: Vec<&[u8]> = given.sections.iter().map(Vec::as_slice).collect();
            self.put(EntryKind::Check, key, &parts);
            self.lint_store(m, key, &self.lines(m));
        }
        lock(&self.counters)
            .modules_checked
            .push(self.table.modules[m].path.clone());
        self.report_lock().ok(Stage::ModuleFinish);
        let input = if parses {
            CheckInput::Fresh
        } else {
            CheckInput::Full
        };
        self.read_check(m, &given.sections, input)
    }

    /// The diagnostics of module `m`'s `check` entry (`Rows` of
    /// `selfhost/src/check/kept.hd`): after each, whether it is at another
    /// module's declaration, and its labels, each in the module's own file or at
    /// a declaration. `None` when they do not read.
    pub(crate) fn check_rows(&self, m: usize, bytes: &[u8]) -> Option<DiagBuf> {
        let lines = self.lines(m);
        let file = FileId::from_raw(u32_of(m));
        let declaration = |r: &mut Reader<'_>| {
            let slot = r.u32();
            let mut tables = Reader::new(r.blob());
            let tables = Tables::read(&mut tables, &self.pool, &self.paths, &self.syms)?;
            Some(self.item_span(tables.def(r.u32())?, slot))
        };
        let mut r = Reader::new(bytes);
        diag_rows::read_rows(&mut r, &lines, file, Code::from_name, |r, buf| {
            if r.u8() == 1 {
                *buf.primary.last_mut()? = declaration(r)?;
            }
            for _ in 0..r.count() {
                let at = match r.u8() {
                    0 => diag_rows::read_span(r, &lines, file),
                    _ => declaration(r)?,
                };
                buf.add_label(at, r.str());
            }
            Some(())
        })
    }

    /// `module.dbg.release`: a release build rejects each reference to
    /// `dbg` in the user's own code, with the call's statement deleted by
    /// the fix-it. The references are the same in every profile, so this
    /// reads them from the `check` entries here, where the profile is known,
    /// and no entry depends on it. Only a program goal builds in release
    /// (`Run::build_profile`); a test run keeps the test profile.
    fn dbg_in_release(&self) {
        if self.build_profile != BuildProfile::Release {
            return;
        }
        let std = self.table.packages.len() - 1;
        for (m, module) in self.table.modules.iter().enumerate() {
            let package = usize::from(module.package);
            if package == std || self.fetched.get(package).copied().unwrap_or(false) {
                continue;
            }
            let Some(refs) = self.dbg_refs[m].get() else {
                continue;
            };
            for r in refs {
                let what = if r.call { "call" } else { "use" };
                let msg =
                    format!("`dbg` is for debug builds; a release build rejects this {what} of it");
                let mut diags = lock(&self.diags);
                diags.error(Code::DbgInRelease, r.span, &msg);
                if r.call
                    && let Some(del) = self.statement_deletion(m, r.span)
                {
                    diags.add_fix(
                        "delete the `dbg` statement",
                        hd_diag::FixSafety::Suggestion,
                        &[(del, "")],
                    );
                }
            }
        }
    }

    /// The span to delete to remove the statement that is the call at
    /// `call`: the whole line when the statement is alone on it. `None` when
    /// the call is no statement of its own, so deleting it would change types.
    fn statement_deletion(&self, m: usize, call: Span) -> Option<Span> {
        let src = self.src(m);
        let stmt = src.root().descendants().find(|n| {
            n.kind() == hd_syntax::SyntaxKind::ExprStmt
                && n.children().next().is_some_and(|c| src.span(c) == call)
        })?;
        let span = src.span(stmt);
        let text = self.texts[m].as_bytes();
        let (mut lo, mut hi) = (span.lo as usize, span.hi as usize);
        let line = text[..lo]
            .iter()
            .rposition(|&b| b == b'\n')
            .map_or(0, |i| i + 1);
        let alone_before = text[line..lo].iter().all(|b| matches!(b, b' ' | b'\t'));
        let rest = text[hi..]
            .iter()
            .position(|&b| b == b'\n')
            .unwrap_or(text.len() - hi);
        let alone_after = text[hi..hi + rest]
            .iter()
            .all(|b| matches!(b, b' ' | b'\t' | b'\r'));
        if alone_before && alone_after {
            lo = line;
            hi = (hi + rest + 1).min(text.len());
        }
        Some(Span {
            file: span.file,
            lo: u32_of(lo),
            hi: u32_of(hi),
        })
    }

    /// Reads diagnostics and the meta section; the rest waits for `Collect`.
    /// The length of the row that it makes of them, if any.
    pub(crate) fn read_check(
        &self,
        m: usize,
        sections: &[impl AsRef<[u8]>],
        input: CheckInput,
    ) -> Option<usize> {
        self.keep_input(
            m,
            |e| &mut e.check,
            || {
                sections
                    .iter()
                    .map(|section| section.as_ref().to_vec())
                    .collect()
            },
        );
        let (Some(d), Some(meta)) = (sections.first(), sections.get(1)) else {
            let _ = self.check[m].set(None);
            return None;
        };
        let lines = self.lines(m);
        let file = FileId::from_raw(u32_of(m));
        let Some(buf) = self.check_rows(m, d.as_ref()) else {
            let _ = self.check[m].set(None);
            return None;
        };
        // A module that does not parse has its parse errors besides.
        let has_errors = buf.has_errors() || !self.parses(m);
        lock(&self.diags).append(&buf);
        let regs = sections
            .get(4)
            .map_or_default(|b| decode_regs(&mut Reader::new(b.as_ref()), &lines));
        let _ = self.regs[m].set(regs);
        let mut dbg = Vec::new();
        if let Some(b) = sections.get(6) {
            let mut r = Reader::new(b.as_ref());
            for _ in 0..r.count() {
                let (lo, hi) = (lines.read(&mut r), lines.read(&mut r));
                let call = r.u8() != 0;
                dbg.push(crate::check::DbgRef {
                    span: Span { file, lo, hi },
                    call,
                });
            }
        }
        let _ = self.dbg_refs[m].set(dbg);
        if let Some(b) = sections.get(10) {
            let _ = self.input_bindings[m].set(b.as_ref().to_vec());
        }
        let Some(joint) = sections
            .get(8)
            .and_then(|b| joint::decode_joint(b.as_ref(), &lines))
        else {
            let _ = self.check[m].set(None);
            return None;
        };
        let mut meta_reader = Reader::new(meta.as_ref());
        let content = meta_reader.hash();
        let has_init = !meta_reader.at_end() && meta_reader.u8() != 0;
        // Like rustc's should_codegen, gate the work on the requested output.
        // Fresh bodies recorded closure origins during checking. A fetched
        // entry still supplies those locations to other modules' diagnostics.
        // Cost: skip joining and retaining all section bytes for a fresh row.
        let (retain, row) = match input {
            CheckInput::Row => (false, None),
            CheckInput::Full => (true, None),
            CheckInput::Fresh | CheckInput::Fetched => {
                let row = self.record_row(m, sections);
                let retain = row.is_none()
                    || matches!(input, CheckInput::Fetched)
                    || self.check_output == CheckOutput::DiagnosticsAndPositions;
                (retain, row)
            }
        };
        let _ = self.check[m].set(Some(CheckOut {
            entry: retain.then(|| Arc::from(join_sections(sections))),
            summary: sections.get(5).map_or(&[][..], AsRef::as_ref).into(),
            c_tables: sections.get(9).map_or(&[][..], AsRef::as_ref).into(),
            content,
            has_errors,
            joint,
            has_init,
        }));
        row
    }

    /// Holds module `m`'s row of its stored entry's `sections`, unless a step
    /// after the module checks reads the whole entry: the entry capabilities
    /// read an entry or test module's items. These facts are functions of the
    /// check key, so a module whose key matches a row needs no entry; a check
    /// run collects no program. The length of the row.
    fn record_row(&self, m: usize, sections: &[impl AsRef<[u8]>]) -> Option<usize> {
        let regs = self.regs[m].get().map_or(&[][..], Vec::as_slice);
        (self.analyze() && !self.capabilities_read(m, regs))
            .then(|| self.rows.make_check(m, sections))
    }

    /// Whether the entry capabilities read module `m`'s items: an entry
    /// module's or one with test bodies, of the root package.
    pub(crate) fn capabilities_read(
        &self,
        m: usize,
        regs: &[crate::check::tests::TestReg],
    ) -> bool {
        let module = &self.table.modules[m];
        module.package == 0
            && (self.entry_module(m) && module.role != Role::Test
                || regs.iter().any(|r| r.body.is_some()))
    }

    #[inline(never)]
    pub(crate) fn package_result(&self, sp: &dyn Spawn) {
        self.report_lock().ok(Stage::PackageResult);
        if self.metadata_only {
            return;
        }
        self.settle_unsupported();
        self.settle_poison();
        self.unit_errors();
        self.crossing_errors();
        // `InitOrder(F)` reads the init summaries of the unit's modules,
        // so it runs once they are checked.
        let kept = self.kept.get();
        let units: Vec<usize> = (0..self.table.units.len())
            .filter(|f| !kept.is_some_and(|k| k[*f]) && self.builds(UnitId::from_raw(u32_of(*f))))
            .collect();
        // Coherence and every unit's init order are parts of one `graph`
        // entry: a hit runs neither. Coherence runs here, after every
        // interface and check, so the entry's key holds both kinds of part.
        let orders: Vec<TaskId> = if self.graph_hit(&units) {
            Vec::new()
        } else {
            let mut t = vec![sp.add(TaskKind::Coherence, &[])];
            t.extend(
                units
                    .iter()
                    .map(|f| sp.add(TaskKind::InitOrder(u32_of(*f)), &[])),
            );
            t
        };
        self.dbg_in_release();
        self.lint_dbg_in_dependencies();
        match &self.goal {
            Goal::Program { .. }
            | Goal::ReplInput { .. }
            | Goal::Tests { .. }
            | Goal::Scenario { .. }
            | Goal::Fixture { .. }
            | Goal::Engine => {
                // A run with a query (`hd lsp`, the REPL's completion)
                // answers it from the checks and builds no program.
                if !lock(&self.diags).has_errors() && self.query.is_none() {
                    sp.add(TaskKind::Ext(ExtTask::Collect), &orders);
                }
            }
            Goal::Analyze | Goal::CheckTests => {
                self.report_lock().not_implemented(
                    Stage::Collect,
                    "no program root: a library package needs a test plan (§13.1)",
                );
                for s in [Stage::Emit, Stage::Link, Stage::Precompile, Stage::Run] {
                    self.blocked(s);
                }
            }
        }
    }
}
