//! `UnitIface(F)`: a unit's job, what the front stage asks while it runs,
//! the entry it gives, and what a REPL session keeps of its inputs.

use super::*;
use crate::unit_stage::UnitGoal;
use hd_intern::PathKind;
use hd_types::wire::Tables;

impl Run<'_> {
    /// Re-emits a unit's stage-A diagnostics against this run's files,
    /// with the severity each was reported with.
    pub(crate) fn emit_iface_diags(&self, fi: usize, diags: &IfaceDiags) {
        let modules = &self.table.units[fi].modules;
        self.place_module_diags(modules, diags, &mut lock(&self.diags));
    }

    /// `diags`, which count their modules in `modules`, each placed in this
    /// run's files, onto `d`.
    fn place_module_diags(&self, modules: &[ModuleId], diags: &IfaceDiags, d: &mut DiagBuf) {
        // The row of an interface is of a unit whose modules all parse, so each
        // anchor names a declaration of this run.
        let place = |m: usize, anchor: &hd_iface::anchor::Anchor| {
            let mid = modules.get(m)?;
            self.span_index(mid.idx())
                .resolve(&self.src(mid.idx()), anchor)
        };
        for (m, code, severity, anchor, msg, fixes, labels) in diags {
            let Some(mid) = modules.get(*m) else {
                continue;
            };
            let span = place(*m, anchor).unwrap_or(Span {
                file: FileId::from_raw(mid.raw()),
                lo: 0,
                hi: 0,
            });
            d.push(*code, *severity, span, msg);
            for label in labels {
                if let Some(span) = self.place_label(label) {
                    d.add_label(span, &label.message);
                }
            }
            for fix in fixes {
                // A fix-it with an edit this run cannot place is left out.
                let edits: Option<Vec<(Span, &str)>> = fix
                    .edits
                    .iter()
                    .map(|(m, anchor, lo, hi, text)| {
                        let at = place(*m, anchor)?;
                        let (lo, hi) = (at.lo.wrapping_add(*lo), at.lo.wrapping_add(*hi));
                        Some((Span { lo, hi, ..at }, text.as_str()))
                    })
                    .collect();
                if let Some(edits) = edits {
                    let safety = if fix.exact {
                        hd_diag::FixSafety::Exact
                    } else {
                        hd_diag::FixSafety::Suggestion
                    };
                    d.add_fix(&fix.title, safety, &edits);
                }
            }
        }
    }

    /// `UnitIface(F)` (`crates/hd_iface/DESIGN.md` §4.10): the build of the
    /// interface of unit `fi`, which no row had. Holds its row and that of
    /// what its uses report; the loop says when they are taken.
    pub(crate) fn unit_iface(&self, fi: usize) -> graph::Ended {
        let unit = &self.table.units[fi];
        hd_base::work::add(hd_base::work::Counter::StageIfaces, 1);
        let entry = self.front(fi, &unit.path, self.unit_job(fi, UnitGoal::Entry));
        let entry = entry.and_then(|columns| {
            let bug = |why: String| selfhost::resolve_bug(&unit.path, &why);
            selfhost::UnitEntry::of(columns).map_err(bug)
        });
        let failed = match entry {
            Ok(entry) => {
                let row = rows::row(&entry.sections);
                let uses = rows::row(&[&entry.use_diags]);
                let mut found = Writer::default();
                found.blob(&entry.reads);
                found.bytes.extend_from_slice(entry.digest());
                let ended = graph::Ended::Built(fi, found.bytes, row.len(), uses.len());
                self.rows.make(rows::Kind::Interface, fi, row);
                self.rows.make(rows::Kind::Header, fi, uses);
                *lock(&self.built[fi]) = Some(entry.broken);
                return ended;
            }
            Err(e) => e,
        };
        self.stage::<()>(Stage::UnitIface, Err(failed));
        let _ = self.iface[fi].set(None);
        graph::Ended::Stopped(fi)
    }

    /// The front stage's job for all the modules of unit `fi`.
    fn unit_job(&self, fi: usize, goal: UnitGoal) -> Vec<u8> {
        let modules = &self.table.units[fi].modules;
        unit_stage::job(goal, fi, modules, false)
    }

    /// The answer to a request of a job in the front stage
    /// (`crates/hd_iface/DESIGN.md` §4.13). The first word is the question,
    /// and what the job tells the driver follows its first line.
    fn unit_answer<'a>(&'a self, job: &mut UnitJob<'a>, request: &[u8]) -> Vec<u8> {
        let line = request.split(|b| *b == b'\n').next().unwrap_or_default();
        let told = request.get(line.len() + 1..).unwrap_or_default();
        let line = String::from_utf8_lossy(line);
        let (question, key) = line.split_once(' ').unwrap_or((&line, ""));
        let held = || (self.table.unit_at(key)).and_then(|u| Some((u, self.held(u)?)));
        if let Some(answer) = self.editor_answer(question, key) {
            return answer;
        }
        let answer = match question {
            "project" => return self.project().to_vec(),
            "source" => {
                return (self.table.module(key)).map_or_default(|m| self.source(m.idx(), job));
            }
            // The file `source` asked it to parse.
            "parsed" => {
                if let Some(parsing) = job.parsing.take() {
                    job.failed = parsing.end(told).err().or(job.failed.take());
                }
                return Vec::new();
            }
            // The index `hints` or a job of its own asked it to build.
            "index" => {
                job.failed = self.keep_index(told).err().or(job.failed.take());
                job.index = None;
                return Vec::new();
            }
            "interface" => {
                hd_base::work::add(hd_base::work::Counter::StageInterfaces, 1);
                return held().map_or_default(|(u, iface)| {
                    let modules: Vec<&str> = (self.table.units[u.idx()].modules.iter())
                        .map(|m| self.table.modules[m.idx()].path.as_str())
                        .collect();
                    unit_stage::dependency(iface, &modules)
                });
            }
            // The rest of a file outside a source root that would be the
            // module, for an error that says so.
            "outside" => (self.table.outside_source(key)).map_or_default(str::to_owned),
            // For a job of no unit, whose unit may not be there.
            "iface" => u8::from(held().is_some()).to_string(),
            // The units with an implementation that neither its trait nor its
            // type leads to, of those there, from the place `key` on.
            "loose" => {
                let loose = lock(&self.loose);
                let from = key.parse().unwrap_or(usize::MAX).min(loose.len());
                let mut w = Writer::default();
                loose[from..].iter().for_each(|u| w.u32(*u));
                return w.bytes;
            }
            "deep" => held().map_or_else(|| "-".to_owned(), |(_, i)| format!("{:032x}", i.deep.0)),
            "hints" => loop {
                if let Some(index) = self.held_index() {
                    break unit_stage::hint_rows(index, key);
                }
                if let Some(claim) = self.index_job.claim() {
                    job.index = Some(claim);
                    break "?".to_owned();
                }
                self.index_job.wait();
            },
            // The bindings of a module of a REPL input's session, which its
            // check gave before the input's.
            "earlier" => {
                return self
                    .table
                    .module(key)
                    .and_then(|m| self.input_bindings[m.idx()].get())
                    .cloned()
                    .unwrap_or_default();
            }
            _ => String::new(),
        };
        answer.into_bytes()
    }

    /// Module `m`'s file for the instance whose job is `job`: its text to
    /// parse, or the parse another instance made.
    fn source<'a>(&'a self, m: usize, job: &mut UnitJob<'a>) -> Vec<u8> {
        use selfhost::{Wanted, parsed, source};
        let text = &self.texts[m];
        match self.files.source(m, text, job.at) {
            skims::Source::Parse(None) => source(text, Wanted::No),
            skims::Source::Parse(parsing) => {
                job.parsing = parsing;
                source(text, Wanted::Yes)
            }
            skims::Source::Columns(answer) => answer,
            // Its `Parse` has the syntax, so this waits for no job.
            skims::Source::Taken => {
                let parse = self.parse_of(m);
                parsed(|out| {
                    let nodes = [&parse.broken[..], &parse.whole];
                    hd_syntax::columns::write_file(text, &parse.tokens, &parse.tree, nodes, out);
                })
            }
        }
    }

    /// The columns of `job`, a job of unit `fi` in the instance the unit
    /// belongs to. A stop names `path`.
    pub(crate) fn front(
        &self,
        fi: usize,
        path: &str,
        job: Vec<u8>,
    ) -> Result<selfhost::UnitColumns, NotImplemented> {
        let near = self.table.units[fi].modules[0].idx();
        self.serving((fi, near), |instance, serve| {
            instance.resolve(path, job, serve)
        })
    }

    /// `run` in the instance unit `fi` belongs to, or one that parsed module
    /// `near`, with what answers the requests of its job.
    pub(crate) fn serving<R>(
        &self,
        (fi, near): (usize, usize),
        run: impl FnOnce(
            &mut selfhost::Held<'_>,
            &mut dyn FnMut(&[u8]) -> Vec<u8>,
        ) -> Result<R, NotImplemented>,
    ) -> Result<R, NotImplemented> {
        let unit = self.table.units[fi].id;
        let near = self.files.parsed_by(near);
        let mut instance = self.files.stages.hold(Some(unit), near)?;
        self.answering(&mut instance, run)
    }

    /// `run` in `instance`, with what answers the requests of its job.
    pub(crate) fn answering<R>(
        &self,
        instance: &mut selfhost::Held<'_>,
        run: impl FnOnce(
            &mut selfhost::Held<'_>,
            &mut dyn FnMut(&[u8]) -> Vec<u8>,
        ) -> Result<R, NotImplemented>,
    ) -> Result<R, NotImplemented> {
        let mut job = UnitJob {
            at: instance.at,
            ..UnitJob::default()
        };
        let ran = run(instance, &mut |request| self.unit_answer(&mut job, request));
        match job.failed.take() {
            Some(bug) => Err(bug),
            None => ran,
        }
    }

    /// Where the store keeps std's import index.
    fn index_key(&self) -> Hash128 {
        let mut key = hd_base::StableHasher::new("import-index");
        key.hash(self.host.std.hash);
        key.finish()
    }

    fn read_index(rows: &[u8]) -> Result<hd_iface::iface::ImportIndex, NotImplemented> {
        std::str::from_utf8(rows)
            .ok()
            .and_then(hd_iface::iface::ImportIndex::from_rows)
            .ok_or_else(|| selfhost::resolve_bug("std", "its import index does not read"))
    }

    /// The import index a run or the store holds. The front stage asks
    /// while its own job runs, so this starts no job. The stage builds a
    /// missing index itself.
    fn held_index(&self) -> Option<&hd_iface::iface::ImportIndex> {
        self.host.std.held_import_index().or_else(|| {
            self.index_entry
                .get_or_init(|| self.stored_index())
                .as_ref()
        })
    }

    fn stored_index(&self) -> Option<hd_iface::iface::ImportIndex> {
        let key = self.index_key();
        let Some(sections) = self.fetch(EntryKind::Graph, key) else {
            // No other build waits for this one's: each makes its own.
            self.host.store.abandon(EntryKind::Graph, &key);
            return None;
        };
        Self::read_index(sections.first()?.as_ref()).ok()
    }

    /// Keeps the index the front stage built, for this run, later ones and
    /// the store.
    fn keep_index(&self, rows: &[u8]) -> Result<(), NotImplemented> {
        self.host.std.keep_import_index(Self::read_index(rows)?);
        self.put(EntryKind::Graph, self.index_key(), &[rows]);
        Ok(())
    }

    /// `HeaderCheck(F)`: what the uses of unit `fi` report when they name
    /// nothing, of an interface that this run did not build. Or which of its
    /// paths name no module, for a unit that the run builds no interface of
    /// ([`UnitGoal::Paths`]).
    pub(crate) fn header_check(&self, fi: usize) -> graph::Ended {
        let keys = self.looping.uses[fi].get();
        let goal = match keys {
            Some(_) => UnitGoal::Uses,
            None => UnitGoal::Paths,
        };
        let path = &self.table.units[fi].path;
        let job = self.unit_job(fi, goal);
        let found = self.front(fi, path, job);
        let row = found.and_then(|[.., uses]| {
            let uses = uses.ok_or_else(|| selfhost::resolve_bug(path, "it gave no uses"))?;
            Ok(rows::row(&[uses]))
        });
        let Some(&keys) = keys else {
            let row = self.stage(Stage::HeaderCheck, row);
            if let Some(uses) = row.as_ref().and_then(rows::sections) {
                self.emit_uses(fi, &uses[0]);
            }
            return graph::Ended::Pathed(fi);
        };
        self.computed(Stage::HeaderCheck);
        let len = match row {
            Ok(row) => {
                self.rows.make(rows::Kind::Header, fi, Arc::clone(&row));
                let uses = rows::sections(&row).unwrap_or_default();
                uses.first()
                    .is_some_and(|uses| self.report_uses(fi, uses, keys))
                    .then_some(row.len())
            }
            Err(e) => {
                self.stage::<()>(Stage::HeaderCheck, Err(e));
                None
            }
        };
        graph::Ended::Used(fi, len)
    }

    /// Reports what the uses of unit `fi` were found to, `uses`, found under
    /// `key`, and leaves it for later builds beside the interface of the key
    /// `own`. Whether it reads.
    pub(crate) fn report_uses(
        &self,
        fi: usize,
        uses: &CacheSection,
        (own, key): (Hash128, Hash128),
    ) -> bool {
        if !self.emit_uses(fi, uses) {
            return false;
        }
        self.report_lock().ok(Stage::HeaderCheck);
        // The bytes alone, without the record they are in.
        if let Some(left) = &self.reusing
            && let Some(left) = lock(left).get_mut(&own)
        {
            left.header = Some((key, rows::row(&[uses])));
        }
        let m = self.table.units[fi].modules[0].idx();
        self.keep_input(m, |e| &mut e.header, || uses.to_vec());
        true
    }

    fn emit_uses(&self, fi: usize, uses: &[u8]) -> bool {
        if let Some(uses) = decode_iface_diags(uses) {
            self.emit_iface_diags(fi, &uses);
            return true;
        }
        self.no_uses(fi);
        false
    }

    pub(crate) fn no_uses(&self, fi: usize) {
        let path = &self.table.units[fi].path;
        let e = selfhost::resolve_bug(path, "its use diagnostics do not read");
        self.stage::<()>(Stage::HeaderCheck, Err(e));
    }

    /// The interface of unit `f`, as this run holds it.
    pub(crate) fn held(&self, f: UnitId) -> Option<&HeldIface> {
        self.iface.get(f.idx())?.get()?.as_ref()
    }

    /// The interface of unit `f`, which the first ask decodes: each item
    /// record still waits for its own first use (#213).
    pub(crate) fn iface_of(&self, f: UnitId) -> Option<&Arc<UnitIface>> {
        let held = self.held(f)?;
        let read = || {
            let path = &self.table.units[f.idx()].path;
            let read = read_iface(&self.names(), path, held);
            if read.is_none() {
                let bug = selfhost::resolve_bug(path, "its interface entry does not read");
                self.stage::<()>(Stage::UnitIface, Err(bug));
            }
            read.map(Arc::new)
        };
        held.made.get_or_init(read).as_ref()
    }

    fn span_index(&self, m: usize) -> &hd_iface::anchor::SpanIndex {
        self.span_indexes[m].get_or_init(|| hd_iface::anchor::SpanIndex::new(&self.src(m)))
    }

    pub(crate) fn place_label(&self, label: &IfaceLabel) -> Option<Span> {
        let module = self.table.module(&label.module)?;
        self.span_index(module.idx())
            .resolve(&self.src(module.idx()), &label.anchor)
    }

    /// Reads unit `fi` from the session when it is an earlier REPL
    /// input's ([`Session::inputs`]): its interface, its header findings,
    /// its init order (one module, so no cycle) and its module's check,
    /// with no task, no key and no store read. Whether it did.
    pub(crate) fn read_kept(&self, fi: usize) -> bool {
        let Some(kept) = self.kept_unit(fi) else {
            return false;
        };
        let (Some(iface), Some(uses), Some(check)) =
            (&kept.iface, &kept.header, kept.check.as_deref())
        else {
            return false;
        };
        let (Some(diags), Some(uses)) = (
            decode_iface_diags(&iface.sections[1]),
            decode_iface_diags(uses),
        ) else {
            return false;
        };
        self.emit_iface_diags(fi, &diags);
        lock(&self.counters)
            .deep_hashes
            .insert(self.table.units[fi].path.clone(), iface.deep);
        self.report_lock().ok(Stage::UnitIface);
        if iface.loose {
            lock(&self.loose).push(u32_of(fi));
        }
        // This run's names, not those of the run that built it.
        let _ = self.iface[fi].set(Some(HeldIface {
            made: Arc::default(),
            ..iface.clone()
        }));
        self.report_lock().ok(Stage::HeaderCheck);
        self.emit_iface_diags(fi, &uses);
        let _ = self.init_runs[fi].set(Vec::new());
        self.report_lock().ok(Stage::InitOrder);
        let m = self.table.units[fi].modules[0].idx();
        self.report_lock().ok(Stage::ModulePrep);
        self.read_check(m, check, CheckInput::Full);
        true
    }

    /// The number of the REPL input module `m` is, if it is one
    /// ([`Goal::ReplInput`]).
    pub(crate) fn repl_number(&self, m: usize) -> Option<u32> {
        self.repl_inputs().numbers[m]
    }

    pub(crate) fn repl_inputs(&self) -> &ReplInputs {
        &self.repl_inputs
    }

    /// Whether this run builds unit `f`: a run of one entry, or a check of some
    /// files, builds what they reach, and a REPL input's what the input does
    /// (`cli.repl.uses.other`), so a broken module that it never reaches does
    /// not stop it. Every other run builds them all.
    pub(crate) fn builds(&self, f: UnitId) -> bool {
        (self.looping.about.get()).is_some_and(|about| about.units[f.idx()])
    }

    /// Whether this run builds module `m`: a module of a unit it builds, which
    /// it also reaches. A module of such a unit that it does not reach is empty
    /// for the run, as are its items.
    pub(crate) fn builds_module(&self, m: usize) -> bool {
        (self.looping.about.get()).is_some_and(|about| about.modules[m])
    }

    /// Whether this run checks the bodies of module `m`.
    pub(crate) fn checks_module(&self, m: usize) -> bool {
        (self.looping.about.get()).is_some_and(|about| about.checked[m])
    }

    /// What the inputs this run built bring into the session
    /// ([`Session::names`], [`Session::impls`]), and what each needs of
    /// the earlier ones and of the library ([`InputEntries::deps`],
    /// [`InputEntries::lib`]), from their interfaces and identifiers. An
    /// identifier names the latest earlier input, of the session or built
    /// here, that brings its name in and did not fail. Cost: each built
    /// input's exports, items and identifiers.
    pub(crate) fn session_names(
        &self,
        inputs: &mut BTreeMap<u32, InputEntries>,
    ) -> (BTreeMap<String, Vec<u32>>, BTreeSet<u32>) {
        let repl = &self.repl_inputs;
        let mut names: BTreeMap<String, Vec<u32>> = BTreeMap::new();
        let mut impls = BTreeSet::new();
        for (&number, entries) in inputs.iter_mut() {
            let Ok(at) = repl.sorted.binary_search_by_key(&number, |(n, _)| *n) else {
                continue;
            };
            let k = repl.sorted[at].1;
            let module = &self.table.modules[k];
            let Some(iface) = self.iface_of(module.unit) else {
                continue;
            };
            let visible = |n: &u32| *n < number && !repl.failed.contains(n);
            let latest = |word: &str| {
                let here = names
                    .get(word)
                    .and_then(|v| v.iter().rev().copied().find(visible));
                let kept = (self.session)
                    .and_then(|s| s.names.get(word)?.iter().rev().copied().find(visible));
                here.max(kept)
            };
            let mut deps: BTreeSet<u32> = BTreeSet::new();
            // What it declares beyond bindings, a later build may call,
            // instantiate or lay out, and that reads what it names.
            let code = (0..iface.items.len())
                .filter_map(|i| iface.items.get(i))
                .any(|item| !matches!(item.data, ItemData::Binding(_)));
            if code {
                deps.extend(identifiers(&self.texts[k]).into_iter().filter_map(latest));
            }
            for path in entries.iface.iter().flat_map(HeldIface::mentions) {
                let unit = self.table.unit_at(path);
                let first = unit.and_then(|u| self.table.units[u.idx()].modules.first());
                deps.extend(first.and_then(|m| self.repl_number(m.idx())));
            }
            // Each checked binder, even in destructuring patterns; and the
            // modules of the declarations that the bindings' types name, which
            // a later input reads the bindings by.
            let stored = self.input_bindings[k].get().map_or(&[][..], Vec::as_slice);
            let mut r = Reader::new(stored);
            let tables = Tables::read(&mut r, &self.pool, &self.paths, &self.syms);
            if let Some(tables) = tables.filter(|_| !stored.is_empty()) {
                for _ in 0..r.count() {
                    let def = tables.def(r.u32()).unwrap_or(DefId::NONE);
                    let _ = (r.u32(), r.u8());
                    let name = self.paths.segment(PathId::from_raw(def.raw()));
                    names.entry(name.to_owned()).or_default().push(number);
                }
                let declared = |p: &&PathId| {
                    !matches!(self.paths.kind(**p), PathKind::Package | PathKind::Module)
                };
                let modules: BTreeSet<usize> = (tables.paths.iter().filter(declared))
                    .filter_map(|p| self.module_nodes.get(&self.paths.def_module(*p)))
                    .map(|m| m.idx())
                    .collect();
                for m in modules {
                    if let Some(n) = self.repl_number(m) {
                        deps.insert(n);
                    } else {
                        (entries.providers).push(self.table.modules[m].path.clone());
                    }
                }
            }
            deps.remove(&number);
            entries.deps = deps.into_iter().collect();
            entries.lib = repl.with_lib[k];
            entries.scope = hd_syntax::top_level_names(&self.texts[k]);
            if iface.items.impls().next().is_some() {
                impls.insert(number);
            }
            // Each name it declares, binds or brings in with `use`, as the
            // library's names are read (`lib_names`): a superset of what its
            // scope binds, so a later build never leaves out a binder. A
            // trait it binds also brings in its methods' names, since a
            // method call finds a trait by its method's name, not its own
            // (`trait.avail.concrete`).
            let syms = &self.names().syms;
            let own = || iface.exports.iter().filter(|e| e.module == module.path);
            let methods = own()
                .filter(|e| e.kind == hd_iface::iface::HeadKind::Trait)
                .filter_map(|e| {
                    let declared = self.iface_of(self.item_unit(e.def)?)?;
                    let item = declared.items.get(*declared.by_def.get(&e.def)?)?;
                    let ItemData::Trait(data) = &item.data else {
                        return None;
                    };
                    Some(
                        data.methods
                            .iter()
                            .map(|(name, _)| *name)
                            .collect::<Vec<_>>(),
                    )
                })
                .flatten();
            let exported = (own().map(|e| e.name).chain(methods))
                .map(|name| syms.resolve(name).to_owned())
                .chain(lib_names(&self.texts[k]));
            for name in exported {
                names.entry(name).or_default().push(number);
            }
        }
        for numbers in names.values_mut() {
            numbers.sort_stable();
            numbers.dedup();
        }
        (names, impls)
    }

    /// The entries REPL input `m` left in the session, when it is an input
    /// before the one this run builds ([`Session::inputs`]).
    fn kept_input(&self, m: usize) -> Option<&InputEntries> {
        let n = self.repl_number(m)?;
        match self.goal {
            Goal::ReplInput { .. } if !self.repl_inputs.builds(n) => self.session?.inputs.get(&n),
            _ => None,
        }
    }

    /// [`Run::kept_input`] for unit `fi`, which an input has to itself.
    fn kept_unit(&self, fi: usize) -> Option<&InputEntries> {
        match self.table.units[fi].modules.as_slice() {
            [m] => self.kept_input(m.idx()),
            _ => None,
        }
    }

    /// Whether module `m` is an earlier REPL input read from the session
    /// ([`Run::read_kept`]).
    pub(crate) fn is_kept(&self, m: usize) -> bool {
        self.kept
            .get()
            .is_some_and(|k| k[self.table.modules[m].unit.idx()])
    }

    /// Records an entry of a REPL input this run builds, when module `m`
    /// is one ([`Session::inputs`]).
    pub(crate) fn keep_input<T>(
        &self,
        m: usize,
        part: fn(&mut InputEntries) -> &mut Option<T>,
        value: impl FnOnce() -> T,
    ) {
        if let Some(n) = self.repl_number(m).filter(|n| self.repl_inputs.builds(*n)) {
            *part(lock(&self.input_entries).entry(n).or_default()) = Some(value());
        }
    }

    /// The scope of each module of the root package (`hd doc` links): the
    /// module's own declarations and the names its `use`s bind.
    pub(crate) fn doc_scopes(&self) -> Vec<(String, Vec<u8>)> {
        let mut out = Vec::new();
        for (m, module) in self.table.modules.iter().enumerate() {
            if module.package != 0
                || !self.parse_of(m).is_ok()
                || self.iface_of(module.unit).is_none()
            {
                continue;
            }
            let fi = module.unit.idx();
            let mid = [ModuleId::from_raw(u32_of(m))];
            let tests = self.role(m) == "test";
            let job = unit_stage::job(UnitGoal::Scope, fi, &mid, tests);
            let given = self.front(fi, &module.path, job);
            if let Some([Some(scope), ..]) = self.stage(Stage::ModulePrep, given) {
                out.push((module.path.clone(), scope));
            }
        }
        out
    }

    /// Where an item, or one of its written types (`slot`), sits in its
    /// file: resolved from the interface's declaration-relative anchors
    /// against this run's parse. Falls back to the start of the module file.
    pub(crate) fn item_span(&self, d: DefId, slot: u32) -> Span {
        let Some(mid) = self.item_module(d) else {
            return Span {
                file: FileId::from_raw(u32::MAX),
                lo: 0,
                hi: 0,
            };
        };
        let module = &self.table.modules[mid.idx()];
        let fallback = Span {
            file: module.file,
            lo: 0,
            hi: 0,
        };
        let Some(iface) = self.iface_of(module.unit) else {
            return fallback;
        };
        let Some((m, anchor)) = iface
            .spans
            .get(&(d, slot))
            .or_else(|| iface.spans.get(&(d, 0)))
        else {
            return fallback;
        };
        let Some(target) = self.table.units[module.unit.idx()].modules.get(*m as usize) else {
            return fallback;
        };
        // The anchors of a unit with a broken module are this run's:
        // its interface is never stored (`unit_iface`).
        self.span_index(target.idx())
            .resolve(&self.src(target.idx()), anchor)
            .unwrap_or(fallback)
    }
}

/// The unit interface of `path` that `held` encodes.
fn read_iface(names: &Names<'_>, path: &str, held: &HeldIface) -> Option<UnitIface> {
    let [blob, _, anchors, private, looped, uses, docs, _] = &held.sections[..] else {
        return None;
    };
    let whole = blob.range.clone();
    let (mut items, exports) = hd_iface::decode_lazy_in(names, Arc::clone(&blob.bytes), whole)?;
    items.attach_docs(docs)?;
    let anchors = hd_iface::anchor::decode(anchors)?;
    let rows = |bytes: &[u8]| {
        Some(
            hd_iface::decode_private_names(names, bytes)?
                .into_iter()
                .collect(),
        )
    };
    let uses = hd_iface::decode_module_uses(uses)?;
    let mut iface = hd_iface::unit_iface(path, items, exports, uses);
    iface.spans = spans_of(&iface.items, &anchors);
    iface.private_names = rows(private)?;
    iface.loop_names = rows(looped)?;
    iface.broken_names = rows(&held.broken)?;
    Some(iface)
}
