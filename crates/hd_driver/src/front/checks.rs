//! The checks of a module: its key, its bodies, its `check` entry, and the
//! package's result over all of them.

use super::*;
use hd_types::wire::Tables;

impl Run<'_> {
    fn check_key(&self, m: usize) -> Option<Hash128> {
        let module = &self.table.modules[m];
        let templates = self.template_sources(m)?;
        // The units the check reads directly, each with what a check reads
        // of its closure: O(those units), not O(their closures).
        let mut units = self.module_units(m);
        units.sort_stable_by_key(|u| u.raw());
        units.dedup();
        let mut closure = Vec::new();
        for c in units {
            closure.push((
                self.table.units[c.idx()].path.as_str(),
                self.check_reads(c)?,
            ));
        }
        closure.push(("$language", self.language_key()?));
        closure.extend(templates.iter().map(|(p, h)| (p.as_str(), *h)));
        // A REPL input sees `src/lib.hd`'s private declarations, which no
        // interface carries (`cli.repl.package.lib`).
        if let Some(lib) = self.session_lib(m) {
            closure.push(("$lib", self.skim_of(lib).file.token_hash));
        }
        // Nor does one carry an earlier input's bindings, whose types come
        // from its statements (`cli.repl.declarations.bindings`).
        for &(_, k) in self.earlier_inputs(m) {
            closure.push(("$input", self.skim_of(k).file.token_hash));
        }
        // A dependency's module is checked against the root's profile, so its
        // key holds that and its own package.
        let package = if module.package == 0 {
            self.check_package
        } else {
            let mut k = hd_base::StableHasher::new("pkg-dep");
            k.hash(self.root_settings);
            k.hash(self.package_key_of(module.package));
            k.finish()
        };
        // An entry module's check holds its entry-point findings, and a
        // module's check holds whether its top level ran as entry
        // behavior, which the goal decides.
        // Outside test files the only extra input in the test role is
        // the module's tests block. Without one, either command can use
        // the other's Check entry. Entry behavior stays keyed separately.
        let mut role = if module.role == Role::Test || self.skim_of(m).file.has_tests_block {
            self.role(m)
        } else {
            ROLE
        }
        .to_owned();
        if matches!(self.goal, Goal::Fixture { .. }) {
            role.push_str("+fixture");
        }
        if self.entry_module(m) {
            role.push_str("+entry");
        }
        if self.runs_entry_behavior(m) {
            role.push_str("+entry-behavior");
        }
        if let Some(fuel) = self.body_fuel.filter(|_| module.package == 0) {
            role.push_str("+fuel=");
            role.push_str(&fuel.to_string());
        }
        // Keep fixed-callee summaries and invalidate serialized main and
        // derivation advice. Ephemeral lint facts remain off-band.
        let mut key = hd_base::StableHasher::new("check-main-derivation-facts-v1");
        // CI must not reuse an unchecked result from an ordinary compiler run.
        key.u8(u8::from(self.verify_tir));
        // A body path may name a module another module's text publishes.
        self.hash_publication(m, &mut key);
        if let Some(read) = self
            .host_reads
            .boundaries
            .get(&ModuleId::from_raw(u32_of(m)))
        {
            key.str("boundary");
            key.hash(*read);
        }
        if self.entry_module(m)
            && module.role != Role::Test
            && let Some(read) = self.host_reads.entry
        {
            key.str("entry");
            key.hash(read);
        }
        key.hash(check_key(
            self.toolchain,
            package,
            &module.path,
            &role,
            self.skim_of(m).file.token_hash,
            &closure,
        ));
        Some(key.finish())
    }

    /// What a check of a module of unit `c` reads of the units' interfaces
    /// (#2986), in two parts. The named part is [`Run::named_reads`] of
    /// `c` and of each unit it uses: whatever its modules can name. A
    /// namespace root gives its closure's whole digest instead, since a
    /// qualified path through it reaches every library module of its
    /// package. The unnamed part is the closure's [`Digest::visible`]: the
    /// types, traits and impls that method lookup, the solver, the
    /// trait-`use` hint, and a named signature's types read from any unit.
    /// A free function's signature edit in a unit that `c` does not use
    /// changes neither part, so the check is reused: early cutoff at the
    /// unchanged interface of the unit between, as rustc's red-green
    /// marking stops at a re-run query whose fingerprint is unchanged.
    /// Cost: O(uses(c)) once per unit, over the digests.
    pub(crate) fn check_reads(&self, c: UnitId) -> Option<Hash128> {
        *self.check_reads[c.idx()].get_or_init(|| {
            // Once the digest is set, every interface of the closure is.
            let digest = self.digest(c)?;
            let uses = &self.graph.uses[c.idx()];
            lock(&self.counters).key_steps += 1 + uses.len();
            let mut k = hd_base::StableHasher::new("check-reads");
            k.hash(self.named_reads(c)?);
            k.hash(digest.visible);
            for &v in uses.iter().filter(|v| **v != c) {
                k.str(&self.table.units[v.idx()].path);
                if self.graph.namespaces.get(v.idx()).copied().unwrap_or(false) {
                    k.hash(self.digest(v)?.deep);
                } else {
                    k.hash(self.named_reads(v)?);
                }
            }
            Some(k.finish())
        })
    }

    /// What a check reads of unit `u`'s interface by naming it (#2986):
    /// its `api_hash`, and the `deep_hash` of each unit whose function or
    /// binding it names ([`UnitIface::value_units`]). The types and traits
    /// it names are in the reader's [`Digest::visible`], since the unit
    /// that declares one is in the reader's closure. This is `deep_hash`
    /// with each type-only mention left to that part: GHC's per-entity
    /// fingerprints, where a user of `b` that reads `a.Item` through `b`
    /// is not rebuilt when `a.shape` changes. Cost: O(u's value units),
    /// once per unit.
    fn named_reads(&self, u: UnitId) -> Option<Hash128> {
        *self.named_reads[u.idx()].get_or_init(|| {
            let iface = self.iface_of(u)?;
            lock(&self.counters).key_steps += 1 + iface.value_units.len();
            let mut k = hd_base::StableHasher::new("named-reads");
            k.hash(iface.api_hash);
            for path in &iface.value_units {
                k.str(path);
                k.hash(self.iface_of(self.table.unit_at(path)?)?.deep_hash);
            }
            Some(k.finish())
        })
    }

    /// The template text hashes of the template modules a module's
    /// opt-ins may instantiate. An opt-in checks its template's body, which
    /// no interface carries yet (spec 14 `annot.limit.interfaces`), so an
    /// edit to that body, or to a header or inferred signature it reads,
    /// must reach the key of every module that opts in to it. A module opts
    /// in to a derivation template only when its text names `derive` or
    /// `Structure` and a name its trait goes by. Any module may use a
    /// tuple template, whose member steps come from its body
    /// (`docs/compiler/type-checking.md` (trait solver) §3.9). std's sources
    /// are in the toolchain key already.
    fn template_sources(&self, m: usize) -> Option<Vec<(String, Hash128)>> {
        // The text is read only for a module that may opt in and a
        // closure with a user template to opt in to.
        let opts_in = self.skim_of(m).file.derives;
        // The closure is walked only to find a trait's `pub use` names,
        // for a module that opts in to a derivation template.
        let closure = std::cell::OnceCell::new();
        self.template_hashes(&self.module_units(m), &|trait_| {
            opts_in
                && self.names_trait(
                    closure.get_or_init(|| {
                        self.contexts
                            .closure(&self.graph, self.module_units(m))
                            .union(self.language_context())
                    }),
                    &self.texts[m],
                    trait_,
                )
        })
    }

    /// Whether `text` holds a name the trait `trait_` goes by in
    /// `closure`: its declared name, or the name of a `pub use` of it.
    fn names_trait(&self, closure: &contexts::UnitSet, text: &str, trait_: DefId) -> bool {
        let names = self.names();
        text.contains(names.display_name(trait_))
            || closure
                .iter()
                .filter_map(|c| self.iface_of(UnitId::from_raw(c)))
                .any(|i| {
                    i.exports
                        .iter()
                        .any(|e| e.def == trait_ && text.contains(names.text(e.name)))
                })
    }

    /// The template text hashes (`FileSkim::template_text_hash`) of
    /// the user template modules in the closures of `units`, from their
    /// digests: every module with a tuple
    /// template, and every module with a derivation template whose trait
    /// `wanted` takes. A body edit outside the template and outside every
    /// function whose signature it infers keeps the hash.
    fn template_hashes(
        &self,
        units: &[UnitId],
        wanted: &dyn Fn(DefId) -> bool,
    ) -> Option<Vec<(String, Hash128)>> {
        let mut out = std::collections::BTreeMap::new();
        for &c in units {
            let digest = self.digest(c)?;
            for (p, trait_) in digest.templates.iter() {
                if trait_.is_some_and(|t| !wanted(t)) {
                    continue;
                }
                if let Some(tm) = self.table.module(p) {
                    out.insert(
                        format!("template {p}"),
                        self.skim_of(tm.idx()).file.template_text_hash,
                    );
                }
            }
        }
        Some(out.into_iter().collect())
    }

    /// The user template modules unit `c`'s own interface declares, read
    /// from its item index (only a template's record is read, #213).
    pub(crate) fn own_templates(&self, c: UnitId, iface: &UnitIface) -> &[UnitTemplate] {
        self.unit_templates[c.idx()].get_or_init(|| {
            let items = &iface.items;
            let mut ts: Vec<UnitTemplate> = (0..items.len())
                .filter_map(|i| {
                    let (kind, _) = items.impl_kind(i)?;
                    let template = match kind {
                        hd_iface::ImplKind::Template => true,
                        hd_iface::ImplKind::TupleTemplate | hd_iface::ImplKind::UnionTemplate => {
                            false
                        }
                        _ => return None,
                    };
                    let p = self.item_module_text(*items.defs().get(i)?).into_owned();
                    if p.starts_with("std.") {
                        return None;
                    }
                    let trait_ = match items.get(i)?.data {
                        ItemData::Impl { trait_, .. } if template => Some(trait_),
                        _ => None,
                    };
                    Some((p, trait_))
                })
                .collect();
            ts.sort_stable_by(|a, b| (&a.0, a.1.map(DefId::raw)).cmp(&(&b.0, b.1.map(DefId::raw))));
            ts.dedup();
            ts
        })
    }

    /// A module's cache claim covers its complete check and put on this
    /// worker. Yielding between preparation, bodies and that put lets it
    /// wait for another module while holding this one's claim (#1981).
    /// Modules still run in parallel, as do independent bodies within one.
    /// Returns Body/Finish time to exclude from Prep's stage attribution.
    pub(crate) fn module_prep(&self, mi: usize) -> u64 {
        let Some(key) = self.check_key(mi) else {
            for s in [Stage::ModulePrep, Stage::Body, Stage::ModuleFinish] {
                self.blocked(s);
            }
            let _ = self.check[mi].set(None);
            return 0;
        };
        lock(&self.counters)
            .check_keys
            .insert(self.table.modules[mi].path.clone(), key);
        // A module whose key and text match its row takes the row and reads
        // no entry ([`Self::record_row`]).
        let source = self.skim_of(mi).file.source_hash;
        // Analysis rows omit TIR; executable/session builds need the complete
        // Check entry even when they share the canonical interface record.
        let row = self
            .analyze()
            .then(|| self.rows.get(&self.table, mi, key, source))
            .flatten()
            .filter(|_| !self.queried(mi));
        // A module that does not parse is checked every run, its broken
        // declarations left out (`grammar.recovery.item`), and never
        // stored: the key ignores comments and blank lines, which can
        // still break the parse (a detached documentation comment), so a
        // warm run reports what a clean one does (#310).
        let parses = self.parses(mi);
        if self.stop_source_error() {
            return 0;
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
        // Uses is independent of the check entry. Parse errors can
        // depend on trivia that the check key omits, so never cache them.
        if parses
            && self.records_uses(mi)
            && let Some(parts) = self.lookup(EntryKind::Uses, key)
            && let [bytes] = &parts[..]
            && let Some(index) = self.read_uses(mi, bytes)
        {
            let _ = self.written[mi].set(index);
        }
        let index_uses = self.records_uses(mi);
        let fresh_facts = self.probing(mi) || self.annotates(mi) || index_uses;
        let (cached, _owed) =
            if !parses || analysis_missing || self.renders_module(mi) || fresh_facts {
                (None, None)
            } else if let Some(sections) = row {
                (Some((sections, CheckInput::Row)), None)
            } else {
                match self.lookup_owed(EntryKind::Check, key) {
                    // An entry with errors holds no bodies, which a hover or
                    // references query reads: checked again.
                    Ok(sections)
                        if self.rechecks_queried(mi) && self.entry_has_errors(mi, &sections) =>
                    {
                        (None, None)
                    }
                    Ok(sections) => (Some((sections, CheckInput::Fetched(key))), None),
                    Err(owed) => (None, Some(owed)),
                }
            };
        if let Some((sections, entry)) = cached {
            if let Some(findings) = cached_analysis {
                self.lint_keep(mi, findings);
            }
            self.report_lock().ok(Stage::ModulePrep);
            self.read_check(mi, &sections, entry);
            return 0;
        }
        if self.stop_source_error() {
            return 0;
        }
        let unit = self.table.modules[mi].unit;
        if self.iface_of(unit).is_none() || self.check_view(self.module_units(mi)).is_none() {
            self.blocked(Stage::Body);
            self.blocked(Stage::ModuleFinish);
            let _ = self.check[mi].set(None);
            return 0;
        }
        self.report_lock().ok(Stage::ModulePrep);
        // Preserve stage attribution although these stages no longer
        // need scheduler nodes. The caller excludes their time from Prep.
        let t0 = self.host.clock.now_ns();
        let given = self.check_module(mi);
        if index_uses
            && parses
            && let Some(index) = self.written[mi].get()
        {
            self.put(EntryKind::Uses, key, &[&self.write_uses(mi, index)]);
        }
        let t1 = self.host.clock.now_ns();
        // Publish under the key we looked up. Its inputs are frozen
        // before ModulePrep, so avoid walking the module's uses twice.
        if let Some(given) = given {
            self.module_finish(mi, key, given);
        } else {
            self.blocked(Stage::ModuleFinish);
            let _ = self.check[mi].set(None);
        }
        let t2 = self.host.clock.now_ns();
        let body_ns = t1.saturating_sub(t0);
        let finish_ns = t2.saturating_sub(t1);
        let mut counters = lock(&self.counters);
        *counters.stage_ns.entry("Body").or_default() += body_ns;
        *counters.stage_ns.entry("ModuleFinish").or_default() += finish_ns;
        body_ns.saturating_add(finish_ns)
    }

    /// Whether every module of unit `fi` parses ([`Self::parses`]).
    pub(crate) fn unit_parses(&self, fi: usize) -> bool {
        self.table.units[fi]
            .modules
            .iter()
            .all(|m| self.parses(m.idx()))
    }

    /// Whether the module's bytes parse without a diagnostic: its row or a
    /// `parse` entry says so, else the parse runs and a clean one is
    /// recorded.
    pub(crate) fn parses(&self, m: usize) -> bool {
        // A rejected parse has no disk marker. Reuse its existing AST
        // result rather than reclaiming and cancelling the same key.
        if self.parse[m].get().is_some_and(|parsed| !parsed.is_ok()) {
            return false;
        }
        let source = self.skim_of(m).file.source_hash;
        if self.rows.parsed(&self.table, m, source) {
            return true;
        }
        let key = parse_key(self.toolchain, source);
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

    fn own_context_metadata(&self, unit: UnitId) -> Option<contexts::Metadata> {
        if self.iface[unit.idx()].get()?.is_none() {
            return Some(contexts::Metadata {
                missing: true,
                reach: contexts::UnitSet::singleton(unit.raw()),
                ..contexts::Metadata::default()
            });
        }
        // One actual interface registration, not a closure-sized copy.
        work::context_item_step();
        let impls = self.unit_impls(unit)?;
        Some(contexts::Metadata {
            missing: false,
            providers: false,
            reach: contexts::UnitSet::singleton(unit.raw()),
            universe: if impls.in_universe() {
                contexts::UnitSet::singleton(unit.raw())
            } else {
                contexts::UnitSet::default()
            },
        })
    }

    fn context_metadata(
        &self,
        starts: &[UnitId],
        providers: Option<&contexts::Metadata>,
    ) -> Option<contexts::Metadata> {
        self.metadata_contexts
            .closure(&self.graph, starts, providers, |u| {
                self.own_context_metadata(u)
            })
    }

    pub(crate) fn check_view(
        &self,
        starts: impl IntoIterator<Item = UnitId>,
    ) -> Option<contexts::View<'_, '_>> {
        let starts: Vec<_> = starts.into_iter().collect();
        let language = self
            .language_metadata
            .get_or_init(|| {
                let mut metadata = self.context_metadata(self.language_units(), None)?;
                metadata.providers = true;
                Some(metadata)
            })
            .as_ref()?;
        let metadata = self.context_metadata(&starts, Some(language))?;
        Some(contexts::View {
            run: self,
            units: metadata.reach.clone(),
            metadata,
        })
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
            whole: self.rechecks_queried(m) || self.renders_module(m),
            // `src/lib.hd`'s are seen by every input whose session holds it
            // (`cli.repl.package.lib`).
            lasting: self.repl_number(m).is_some() || self.lib_module() == Some(m),
        }
    }

    /// The units of a question about a closure of `units`, `universe` or
    /// `closure` ([`Self::unit_answer`]).
    pub(crate) fn closure_answer(
        &self,
        question: &str,
        units: impl IntoIterator<Item = UnitId>,
    ) -> String {
        self.check_view(units).map_or_default(|c| {
            let found = if question == "universe" {
                &c.metadata.universe
            } else {
                &c.metadata.reach
            };
            let paths: Vec<_> = (found.iter())
                .map(|u| self.table.units[u as usize].path.as_str())
                .collect();
            paths.join(",")
        })
    }

    /// The facts of module `m` that its check stage notes.
    fn stage_notes(&self, m: usize) -> unit_stage::Notes {
        use unit_stage::Notes;
        if self.probing(m) {
            let receiver = self.probe_node(m);
            Notes::Completion { receiver }
        } else if self.records_uses(m) || self.rechecks_queried(m) {
            Notes::Names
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
    fn module_finish(&self, m: usize, key: Hash128, given: CheckedModule) {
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
        let mut sections = given.sections;
        if parses {
            let parts: Vec<&[u8]> = sections.iter().map(Vec::as_slice).collect();
            self.put(EntryKind::Check, key, &parts);
            self.lint_store(m, key, &self.lines(m));
        }
        lock(&self.counters)
            .modules_checked
            .push(self.table.modules[m].path.clone());
        self.report_lock().ok(Stage::ModuleFinish);
        // A hover or references run reads the queried module's bodies,
        // which an entry with errors leaves out: this run's copy holds
        // them, poison and all, while the stored entry stays as it is.
        let input = match given.whole.filter(|_| self.rechecks_queried(m)) {
            Some([bodies, frames]) => {
                sections[3] = bodies;
                sections[7] = frames;
                CheckInput::Full
            }
            None if parses => CheckInput::Fresh(key),
            None => CheckInput::Full,
        };
        self.read_check(m, &sections, input);
    }

    /// Whether the diagnostics of module `m`'s `check` entry `sections`
    /// hold an error. Cost: one decode of that section.
    fn entry_has_errors(&self, m: usize, sections: &[impl AsRef<[u8]>]) -> bool {
        sections.first().is_some_and(|d| {
            self.check_rows(m, d.as_ref())
                .is_none_or(|d| d.has_errors())
        })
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
    pub(crate) fn read_check(&self, m: usize, sections: &[impl AsRef<[u8]>], input: CheckInput) {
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
            return;
        };
        let lines = self.lines(m);
        let file = FileId::from_raw(u32_of(m));
        let Some(buf) = self.check_rows(m, d.as_ref()) else {
            let _ = self.check[m].set(None);
            return;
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
            return;
        };
        let mut meta_reader = Reader::new(meta.as_ref());
        let content = meta_reader.hash();
        let has_init = !meta_reader.at_end() && meta_reader.u8() != 0;
        // Like rustc's should_codegen, gate the work on the requested output.
        // Fresh bodies recorded closure origins during checking. A fetched
        // entry still supplies those locations to other modules' diagnostics.
        // Cost: skip joining and retaining all section bytes for a fresh row.
        let retain = match input {
            CheckInput::Row => false,
            CheckInput::Full => true,
            CheckInput::Fresh(key) | CheckInput::Fetched(key) => {
                let row = self.record_row(m, key, sections);
                !row || matches!(input, CheckInput::Fetched(_))
                    || self.check_output == CheckOutput::DiagnosticsAndPositions
                    || self.queried(m)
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
    }

    /// Records module `m`'s row from its stored entry's `sections`, unless
    /// a step after the module checks reads the whole entry: the
    /// entry capabilities read an entry or test module's items. These facts are functions of the check key, so a module
    /// whose key matches a row needs no entry; a check run collects no
    /// program.
    fn record_row(&self, m: usize, key: Hash128, sections: &[impl AsRef<[u8]>]) -> bool {
        let regs = self.regs[m].get().map_or(&[][..], Vec::as_slice);
        if !self.analyze() || self.capabilities_read(m, regs) {
            return false;
        }
        let source = self.skim_of(m).file.source_hash;
        self.rows.record(m, key, source, sections);
        true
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
