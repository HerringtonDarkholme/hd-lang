//! `UnitIface(F)`: a unit's job, what the front stage asks while it runs,
//! the entry it gives, and what a REPL session keeps of its inputs.

use super::*;
use hd_intern::PathKind;
use hd_types::wire::Tables;

impl Run<'_> {
    /// The internal error for an interface of `fid` that names unit
    /// `named`, which `fid` does not reach: `named` may be built later, or
    /// wait for `fid`, so the run stops here instead. `None` when `fid`
    /// reaches it, and its own build is what stopped.
    ///
    /// ruled out: `module-cycle` for a user's program. Every name of an
    /// interface comes through a `use` or a `pub use`, which are edges of
    /// the unit graph, or from a language unit, which is built first. Only
    /// a language unit of std that names a later one gets here.
    fn out_of_order(&self, fid: UnitId, named: &str) -> Option<NotImplemented> {
        let f = self.table.unit_at(named)?;
        if f == fid || self.closure(fid).contains(f.raw()) {
            return None;
        }
        let path = &self.table.units[fid.idx()].path;
        Some(selfhost::resolve_bug(
            path,
            &format!("its interface names an item of unit {named}, which it does not use"),
        ))
    }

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
        let mut unbuilt: Option<String> = None;
        let mut asked = resolve_trace::Asked::default();
        let job = self.unit_job(fi, unit_stage::UnitGoal::Entry);
        let entry = self.front(
            (fi, Reads::Uses),
            &unit.path,
            job,
            &mut |request, answer| {
                if let Some(named) = request.strip_prefix("deep ")
                    && answer == b"-"
                {
                    unbuilt.get_or_insert_with(|| named.to_owned());
                }
                if self.resolve_traces.is_some() {
                    resolve_trace::note(&mut asked, request, answer);
                }
            },
        );
        let entry = entry.and_then(|columns| {
            let bug = |why: String| selfhost::resolve_bug(&unit.path, &why);
            selfhost::UnitEntry::of(columns).map_err(bug)
        });
        let failed = match entry {
            // A named unit has no interface. Its own build stopped, or it
            // is out of order.
            Ok(_) if let Some(named) = &unbuilt => {
                let bug = self.out_of_order(unit.id, named);
                if bug.is_none() {
                    self.blocked(Stage::UnitIface);
                }
                bug
            }
            Ok(entry) => {
                let row = rows::row(&entry.sections);
                let uses = rows::row(&[&entry.use_diags]);
                let mut found = Writer::default();
                found.blob(&entry.reads);
                found.bytes.extend_from_slice(entry.digest());
                let ended = graph::Ended::Built(fi, found.bytes, row.len(), uses.len());
                self.rows.make(rows::Kind::Interface, fi, row);
                self.rows.make(rows::Kind::Header, fi, uses);
                *lock(&self.built[fi]) = Some(Built {
                    broken: entry.broken.clone(),
                    trace: self.resolve_traces.is_some().then_some((entry, asked)),
                });
                return ended;
            }
            Err(e) => Some(e),
        };
        if let Some(e) = failed {
            self.stage::<()>(Stage::UnitIface, Err(e));
        }
        let _ = self.iface[fi].set(None);
        graph::Ended::Stopped(fi)
    }

    /// The front stage's job for unit `fi`, for `goal`
    /// (`crates/hd_iface/DESIGN.md` §4.13): its modules, each by the
    /// key of its text. No module is parsed for it.
    fn unit_job(&self, fi: usize, goal: unit_stage::UnitGoal) -> Vec<u8> {
        self.modules_job(fi, &self.table.units[fi].modules, goal, false, &[])
    }

    /// [`Self::unit_job`] of only the modules `mods` of unit `fi`, their
    /// `tests:` blocks too with `tests`. A job for bodies has what it asks of
    /// each module.
    pub(crate) fn modules_job(
        &self,
        fi: usize,
        mods: &[ModuleId],
        goal: unit_stage::UnitGoal,
        tests: bool,
        checks: &[unit_stage::Checking],
    ) -> Vec<u8> {
        // The jobs that build a unit, and those that take one module.
        match goal {
            unit_stage::UnitGoal::Entry => {
                hd_base::work::add(hd_base::work::Counter::StageIfaces, 1);
            }
            unit_stage::UnitGoal::Module => {
                hd_base::work::add(hd_base::work::Counter::StageModules, 1);
            }
            unit_stage::UnitGoal::Uses
            | unit_stage::UnitGoal::Paths
            | unit_stage::UnitGoal::Bodies
            | unit_stage::UnitGoal::Plans
            | unit_stage::UnitGoal::Hints => {}
        }
        let unit = &self.table.units[fi];
        let mods: Vec<_> = mods
            .iter()
            .map(|&m| {
                let roots = self.table.use_roots(m);
                let session = self.session_outer(m.idx());
                let key = self.file_key(m.idx());
                (m, roots, session, key, self.entering(m.idx()))
            })
            .collect();
        let lines = mods
            .iter()
            .enumerate()
            .map(
                |(k, (m, roots, session, key, entering))| unit_stage::ModLines {
                    path: &self.table.modules[m.idx()].path,
                    tests,
                    roots,
                    session: session.as_deref(),
                    source: unit_stage::Source::Key {
                        key,
                        asked: self.queried(m.idx()),
                    },
                    entering,
                    check: checks.get(k),
                },
            );
        let mut job = format!("goal {}\n", goal.word()).into_bytes();
        if self.resolve_traces.is_some() {
            job.extend_from_slice(b"forget\n");
        }
        job.extend(unit_stage::bundle(&unit.path, lines));
        if mods.iter().any(|m| m.4.module) {
            job.extend(unit_stage::host_rows(&self.names(), &self.profile).into_bytes());
        }
        if let Some(steps) = self.body_fuel.filter(|_| unit.package == 0) {
            job.extend(format!("fuel {steps}\n").into_bytes());
        }
        if self.pool.usize_bits() == 64 {
            job.extend_from_slice(b"wasm64\n");
        }
        if goal == unit_stage::UnitGoal::Bodies {
            job.extend(format!("modules {}\n", unit.modules.len()).into_bytes());
            job.extend(self.bound_rows.of(mods.iter().map(|m| m.0)).into_bytes());
        }
        job.extend_from_slice(b"end\n");
        job
    }

    /// The answer to a request a job of unit `fi` in the front stage makes
    /// (`crates/hd_iface/DESIGN.md` §4.13). The first word is the question,
    /// and what the job tells the driver follows its first line.
    fn unit_answer<'a>(&'a self, fi: usize, job: &mut UnitJob<'a>, request: &[u8]) -> Vec<u8> {
        let line = request.split(|b| *b == b'\n').next().unwrap_or_default();
        let told = request.get(line.len() + 1..).unwrap_or_default();
        let line = String::from_utf8_lossy(line);
        let (question, key) = line.split_once(' ').unwrap_or((&line, ""));
        let path = |u: u32| self.table.units[u as usize].path.clone();
        let flag = |on: bool| u8::from(on).to_string();
        let none = || "-".to_owned();
        let unit = || self.table.unit_at(key);
        let iface = |u: UnitId| {
            // A module's job reads its own unit's interface, which an
            // import of a test unit from outside never does
            // ([`Self::of_tests`]). A unit whose build the job's task does not
            // wait for has none, built or not.
            let read = u.idx() == fi
                || !self.of_tests(u) && self.may_read(self.table.units[fi].id, job.reads, u);
            read.then(|| self.held(u)).flatten()
        };
        if let Some(answer) = self.editor_answer(question, key) {
            return answer;
        }
        let answer = match question {
            // The bundle named the module's file by its key, so the text
            // is not hashed again to find it.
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
                return unit()
                    .and_then(|u| Some((u, iface(u)?)))
                    .map_or_default(|(u, iface)| {
                        let modules: Vec<&str> = self.table.units[u.idx()]
                            .modules
                            .iter()
                            .map(|m| self.table.modules[m.idx()].path.as_str())
                            .collect();
                        unit_stage::dependency(iface, &modules)
                    });
            }
            "place" => {
                let unit = (self.table.unit_of_module(key)).map_or_else(none, |u| path(u.raw()));
                let usable = flag(self.table.usable(key));
                let test = flag(self.test_only(key));
                let published = self.table.published(key).map_or_else(none, flag);
                let outside = self.table.outside_source(key).unwrap_or("-");
                format!("{unit} {usable} {test} {published} {outside}")
            }
            "iface" => flag(unit().is_some_and(|u| iface(u).is_some())),
            "deep" => unit()
                .and_then(|u| self.held(u))
                .map_or_else(none, |i| format!("{:032x}", i.deep.0)),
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
            "std" => return self.std_job(),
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
            // `src/lib.hd`, whose scope a REPL input's is nested in.
            "module" => {
                return self.table.module(key).map_or_default(|m| {
                    let unit = self.table.modules[m.idx()].unit;
                    self.modules_job(unit.idx(), &[m], unit_stage::UnitGoal::Uses, false, &[])
                });
            }
            // The units whose implementations neither their trait nor their
            // type leads to, in the closure of a unit under check. A unit
            // whose closure does not read is not checked.
            //
            // Or every unit of the closure, for a rule over all the traits a
            // type implements.
            "universe" | "closure" => unit().map_or_default(|u| self.closure_answer(question, [u])),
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
    /// belongs to. A stop names `path`. `seen` is told each request and its
    /// answer.
    pub(crate) fn front(
        &self,
        (fi, reads): (usize, Reads),
        path: &str,
        job: Vec<u8>,
        seen: &mut dyn FnMut(&str, &[u8]),
    ) -> Result<selfhost::UnitColumns, NotImplemented> {
        self.serving((fi, reads), seen, |instance, serve| {
            instance.resolve(path, job, serve)
        })
    }

    /// [`Self::answering`] in the instance unit `fi` belongs to.
    pub(crate) fn serving<R>(
        &self,
        (fi, reads): (usize, Reads),
        seen: &mut dyn FnMut(&str, &[u8]),
        run: impl FnOnce(
            &mut selfhost::Held<'_>,
            &mut dyn FnMut(&[u8]) -> Vec<u8>,
        ) -> Result<R, NotImplemented>,
    ) -> Result<R, NotImplemented> {
        let unit = &self.table.units[fi];
        let near = unit
            .modules
            .first()
            .and_then(|m| self.files.parsed_by(m.idx()));
        let mut instance = self.files.stages.hold(Some(unit.id), near)?;
        self.answering((fi, reads), &mut instance, seen, run)
    }

    /// `run` in `instance`, with what answers the requests of a job of unit
    /// `fi`, which may read `reads`.
    pub(crate) fn answering<R>(
        &self,
        (fi, reads): (usize, Reads),
        instance: &mut selfhost::Held<'_>,
        seen: &mut dyn FnMut(&str, &[u8]),
        run: impl FnOnce(
            &mut selfhost::Held<'_>,
            &mut dyn FnMut(&[u8]) -> Vec<u8>,
        ) -> Result<R, NotImplemented>,
    ) -> Result<R, NotImplemented> {
        let mut job = UnitJob {
            at: instance.at,
            reads,
            ..UnitJob::default()
        };
        let ran = run(instance, &mut |request| {
            let answer = self.unit_answer(fi, &mut job, request);
            if let Ok(request) = std::str::from_utf8(request) {
                seen(request, &answer);
            }
            answer
        });
        match job.failed.take() {
            Some(bug) => Err(bug),
            None => ran,
        }
    }

    /// Module `m`'s [`unit_stage::file_key`], which each job that takes the
    /// module names. Cost: one hash of the text a run.
    pub(crate) fn file_key(&self, m: usize) -> &str {
        self.file_keys[m].get_or_init(|| unit_stage::file_key(&self.texts[m]))
    }

    /// The front stage's job for std's import index: every module of std
    /// that is no test, as one unit.
    fn std_job(&self) -> Vec<u8> {
        let std = self.table.packages.len() - 1;
        let mods: Vec<_> = (self.table.modules.iter().enumerate())
            .filter(|(_, m)| usize::from(m.package) == std && m.role != Role::Test)
            .map(|(m, module)| {
                let roots = self.table.use_roots(ModuleId::from_raw(u32_of(m)));
                (module, roots, self.file_key(m))
            })
            .collect();
        let entering = unit_stage::Entering::default();
        let lines = mods
            .iter()
            .map(|(module, roots, key)| unit_stage::ModLines {
                path: &module.path,
                tests: false,
                roots,
                session: None,
                source: unit_stage::Source::Key { key, asked: false },
                entering: &entering,
                check: None,
            });
        let mut job = format!("goal {}\n", unit_stage::UnitGoal::Hints.word()).into_bytes();
        job.extend(unit_stage::bundle("std", lines));
        job.extend_from_slice(b"end\n");
        job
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

    /// Std's import index for the Rust checker's hints, which a job of the
    /// front stage builds when neither a run nor the store holds it.
    pub(crate) fn index(&self) -> &hd_iface::iface::ImportIndex {
        loop {
            if let Some(index) = self.held_index() {
                return index;
            }
            // The instance first, so that a job which builds the index
            // waits for no instance.
            let built = self.files.stages.hold(None, None).map(|mut instance| {
                let claim = self.index_job.claim()?;
                let job = self.std_job();
                let ran = self.answering(
                    (0, Reads::Uses),
                    &mut instance,
                    &mut |_, _| {},
                    |instance, serve| instance.index(job, serve),
                );
                drop(claim);
                Some(ran)
            });
            match built {
                Ok(None) => self.index_job.wait(),
                Ok(Some(Ok(()))) if self.held_index().is_some() => {}
                Ok(Some(Ok(()))) => {
                    self.no_index(selfhost::resolve_bug("std", "it gave no import index"));
                }
                Ok(Some(Err(e))) | Err(e) => self.no_index(e),
            }
        }
    }

    /// Reports why there is no import index, and has the run read an empty
    /// one.
    fn no_index(&self, e: NotImplemented) {
        self.stage::<()>(Stage::Body, Err(e));
        self.host
            .std
            .keep_import_index(hd_iface::iface::ImportIndex::default());
    }

    /// `HeaderCheck(F)`: what the uses of unit `fi` report when they name
    /// nothing, of an interface that this run did not build. Or which of its
    /// paths name no module, for a unit that the run builds no interface of
    /// ([`unit_stage::UnitGoal::Paths`]).
    pub(crate) fn header_check(&self, fi: usize) -> graph::Ended {
        let keys = self.looping.uses[fi].get();
        let goal = match keys {
            Some(_) => unit_stage::UnitGoal::Uses,
            None => unit_stage::UnitGoal::Paths,
        };
        let path = &self.table.units[fi].path;
        let job = self.unit_job(fi, goal);
        let found = self.front((fi, Reads::Uses), path, job, &mut |_, _| {});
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

    /// The directory of the items of every interface that the run has. Cost:
    /// one entry per item, once.
    pub(crate) fn iface_index(&self) -> &hd_iface::iface::IfaceIndex {
        // Held while the entries are added, which a thread that finds none
        // left to add reads.
        let mut unindexed = lock(&self.unindexed);
        for unit in unindexed.drain(..) {
            if let Some(iface) = self.iface_of(unit) {
                self.indexed.insert(unit, iface);
            }
        }
        drop(unindexed);
        &self.indexed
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
        lock(&self.unindexed).push(self.table.units[fi].id);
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

    /// The root package's `src/lib.hd`, if it has one.
    pub(crate) fn lib_module(&self) -> Option<usize> {
        self.repl_inputs.lib
    }

    /// Whether REPL input `m`'s session holds `src/lib.hd`
    /// ([`ReplInputs::with_lib`]): only then is the library built for it,
    /// and only then does it see the library's names.
    pub(crate) fn with_lib(&self, m: usize) -> bool {
        self.repl_inputs.with_lib[m]
    }

    /// The library, for REPL input `m`, when its session holds it.
    pub(crate) fn session_lib(&self, m: usize) -> Option<usize> {
        self.lib_module().filter(|_| self.with_lib(m))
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

    /// The inputs before REPL input `m` that it sees, in order: not the
    /// failed ones ([`Packages::failed_inputs`]); none for any other
    /// module.
    pub(crate) fn earlier_inputs(&self, m: usize) -> &[(u32, usize)] {
        let visible = &self.repl_inputs().visible;
        let n = self
            .repl_number(m)
            .map_or(0, |n| visible.partition_point(|(k, _)| *k < n));
        &visible[..n]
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

    /// What a REPL input's session is made of, in the order its scopes
    /// nest: `src/lib.hd`, when it holds it, then the earlier inputs, the
    /// newest last. `None` for any other module.
    fn session_outer(&self, m: usize) -> Option<Vec<unit_stage::Nested>> {
        self.repl_number(m)?;
        let nested = |by: String, k: usize| unit_stage::Nested {
            by,
            module: self.table.modules[k].path.clone(),
            unit: self.table.units[self.table.modules[k].unit.idx()]
                .path
                .clone(),
        };
        let lib = self
            .session_lib(m)
            .map(|l| nested("src/lib.hd".to_owned(), l));
        let earlier = self.earlier_inputs(m).iter();
        Some(
            lib.into_iter()
                .chain(earlier.map(|&(n, k)| nested(format!("repl#{n}"), k)))
                .collect(),
        )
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

    /// `src/lib.hd` lowered against its frozen interface, once per run.
    /// Only the tasks of a REPL input whose session holds the library call
    /// it ([`Run::with_lib`]): the input's closure holds the library's
    /// unit, so its interface is built first. Another module's task may
    /// run before that interface and would fix the result at `None` for the
    /// whole run.
    pub(crate) fn lib_scope(&self) -> Option<&LibScope> {
        self.lib_scope
            .get_or_init(|| {
                let lib = self.lib_module()?;
                let o = self.lower_module(lib, &mut DiagBuf::default())?;
                let private = o
                    .items
                    .into_iter()
                    .filter(|i| !i.public && !matches!(i.data, ItemData::Impl { .. }))
                    .collect();
                Some(LibScope {
                    scope: o.scope,
                    private,
                })
            })
            .as_ref()
    }

    /// One module's items (private ones included), scope and kinds,
    /// against its unit's frozen interface. Header diagnostics are the
    /// unit interface's and use diagnostics its `HeaderCheck`'s, so
    /// `diags` here is the caller's to drop.
    pub(crate) fn lower_module(&self, m: usize, diags: &mut DiagBuf) -> Option<ModOut> {
        let module = &self.table.modules[m];
        self.iface_of(module.unit)?;
        self.stage(Stage::ModulePrep, self.front_module(m, diags))
    }

    /// [`Self::lower_module`] from the front stage: the module its unit's
    /// build made, or the one module lowered over the unit's interface.
    /// cost: the module's sections, written, copied and read once.
    fn front_module(&self, m: usize, diags: &mut DiagBuf) -> Result<ModOut, NotImplemented> {
        let module = &self.table.modules[m];
        let fi = module.unit.idx();
        let mid = [ModuleId::from_raw(u32_of(m))];
        let tests = self.role(m) == "test";
        let job = self.modules_job(fi, &mid, unit_stage::UnitGoal::Module, tests, &[]);
        let [items, docs, facts, uses, tested, ..] =
            self.front((fi, Reads::Module(m)), &module.path, job, &mut |_, _| {})?;
        let sections = [&items, &docs, &facts].map(|s| s.as_deref().unwrap_or_default());
        let read = |bytes: Option<Vec<u8>>| decode_iface_diags(&bytes?);
        let out = hd_iface::module_wire::decode_module(&self.names(), module.file, sections)
            .zip(read(uses))
            .zip(read(tested));
        let Some(((mut out, uses), tested)) = out else {
            let why = "the module it gave does not read";
            return Err(selfhost::resolve_bug(&module.path, why));
        };
        self.place_module_diags(&mid, &uses, diags);
        self.place_module_diags(&mid, &tested, &mut out.test_diags);
        Ok(out)
    }

    /// The scope of each module of the root package, as text (`hd doc`
    /// links): the module's own declarations and the names its `use`s bind.
    pub(crate) fn doc_scopes(&self) -> Vec<(String, Vec<(String, hd_iface::Named)>)> {
        let names = self.names();
        let mut out = Vec::new();
        for (m, module) in self.table.modules.iter().enumerate() {
            if module.package != 0 || !self.parse_of(m).is_ok() {
                continue;
            }
            if let Some(o) = self.lower_module(m, &mut DiagBuf::default()) {
                out.push((module.path.clone(), o.scope.named(&names)));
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
