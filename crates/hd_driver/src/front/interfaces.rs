//! `UnitIface(F)`: a unit's job, what the front stage asks while it runs,
//! the entry it gives, and what a REPL session keeps of its inputs.

use super::*;
use hd_intern::PathKind;
use hd_types::wire::Tables;

impl Run<'_> {
    /// The other units an interface names, with their deep hashes
    /// (§4.11.3): `None` when one of them is not built.
    fn mentions<'a>(
        &self,
        fid: UnitId,
        items: impl IntoIterator<Item = &'a Item>,
        exports: &[hd_iface::Export],
    ) -> Option<Vec<(String, Hash128)>> {
        let mut units = std::collections::BTreeSet::new();
        for d in hd_iface::mentioned_defs(&self.pool, items, exports) {
            if let Some(f) = self.item_unit(d)
                && f != fid
            {
                units.insert(f.raw());
            }
        }
        units
            .into_iter()
            .map(|f| {
                let f = UnitId::from_raw(f);
                Some((
                    self.table.units[f.idx()].path.clone(),
                    self.iface_of(f)?.deep_hash,
                ))
            })
            .collect()
    }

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

    /// The units an interface entry's mention section names, with this
    /// run's deep hashes: `None` when one is not built or is gone.
    fn mentioned(&self, b: &[u8]) -> Option<Vec<(String, Hash128)>> {
        let mut r = Reader::new(b);
        let mut out = Vec::new();
        for _ in 0..r.count() {
            let path = r.str();
            let f = self.table.unit_at(path)?;
            out.push((path.to_owned(), self.iface_of(f)?.deep_hash));
        }
        r.ok().then_some(out)
    }

    /// Re-emits a unit's stage-A diagnostics against this run's files,
    /// with the severity each was reported with.
    pub(crate) fn emit_iface_diags(&self, fi: usize, diags: &IfaceDiags) {
        self.place_iface_diags(fi, diags, &mut lock(&self.diags));
    }

    /// `diags` of unit `fi`, each placed in this run's files, onto `d`.
    fn place_iface_diags(&self, fi: usize, diags: &IfaceDiags, d: &mut DiagBuf) {
        self.place_module_diags(&self.table.units[fi].modules, diags, d);
    }

    /// [`Self::place_iface_diags`] of diagnostics that count their modules
    /// in `modules`.
    fn place_module_diags(&self, modules: &[ModuleId], diags: &IfaceDiags, d: &mut DiagBuf) {
        // A replayed interface is of a unit whose modules all parse
        // (`unit_iface`), so each anchor names a declaration of this run.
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

    /// `UnitIface(F)` (`crates/hd_iface/DESIGN.md` §4.10). Its key
    /// is F's own source and what F's header lowering read last time
    /// (`crates/hd_cache/DESIGN.md` §5.3): the read list, an entry under
    /// `reads_key`, names the modules it asked about and the units whose
    /// interfaces it opened, and `iface_key` adds the run's answer for
    /// each. A unit it never read, such as one a dependency uses
    /// privately, stays out of the key.
    pub(crate) fn unit_iface(&self, fi: usize) {
        let unit = &self.table.units[fi];
        let fid = unit.id;
        // A unit whose direct uses all have a digest has every interface
        // of its closure: O(direct uses), not O(closure).
        if self.graph.uses[fi]
            .iter()
            .any(|&c| c != fid && self.digest(c).is_none())
        {
            self.blocked(Stage::UnitIface);
            let _ = self.iface[fi].set(None);
            return;
        }
        // A REPL input's interface carries every item it declares, for
        // later inputs, which see them whatever their `pub`. Its session
        // scope reads the earlier inputs outside the world, so its key
        // keeps every unit of its closure.
        let input = unit
            .modules
            .iter()
            .any(|m| self.repl_number(m.idx()).is_some());
        let mut reach_hashes = Vec::new();
        if input {
            for c in self
                .closure(fid)
                .iter()
                .map(UnitId::from_raw)
                .filter(|c| *c != fid)
            {
                let Some(i) = self.iface_of(c) else {
                    self.blocked(Stage::UnitIface);
                    let _ = self.iface[fi].set(None);
                    return;
                };
                reach_hashes.push((self.table.units[c.idx()].path.as_str(), i.deep_hash));
            }
        }
        let own = self.reads_key(fi);
        // A module that does not parse leaves out its broken declarations
        // (`grammar.recovery.item`). Its interface is built every run and
        // never stored, so a warm run reports what a clean one does (#310):
        // the key ignores comments, which can break the parse. An
        // unchanged module's clean parse is a `parse` entry, so this
        // parses only edited modules.
        let broken = !self.unit_parses(fi);
        if self.stop_source_error() {
            let _ = self.iface[fi].set(None);
            return;
        }
        if !input && !broken && self.take_reused(fi, own) {
            return;
        }
        let key_of = |reads: &[(String, bool)]| {
            if input {
                iface_key(own, &reach_hashes)
            } else {
                let answers = self.read_answers(fid, reads);
                let rows: Vec<(&str, Hash128)> =
                    answers.iter().map(|(m, h)| (m.as_str(), *h)).collect();
                iface_key(own, &rows)
            }
        };
        // The unit's row of its source set's record (`rows`), checked
        // against the key its read list answers to in this run.
        if !broken
            && let Some((key, row)) = self.rows.iface(&self.table, fi, own)
            && let Some(reads) = decode_reads(&row[0])
            && key_of(&reads) == key
            && let sections = &row[1..]
            && let Some(mentions) = self.iface_hit(fi, sections, None, None)
        {
            let m = unit.modules[0].idx();
            self.keep_input(
                m,
                |e| &mut e.iface,
                || sections.iter().map(|section| section.to_vec()).collect(),
            );
            self.keep_input(m, |e| &mut e.mentions, || mentions.clone());
            if !input && let Some(diags) = sections.get(1).and_then(|d| decode_iface_diags(d)) {
                self.leave_reused(fi, own, reads, key, diags, &mentions);
            }
            return;
        }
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
        match entry {
            // A named unit has no interface. Its own build stopped, or it
            // is out of order.
            Ok(_) if let Some(named) = &unbuilt => {
                if let Some(bug) = self.out_of_order(fid, named) {
                    self.stage::<()>(Stage::UnitIface, Err(bug));
                } else {
                    self.blocked(Stage::UnitIface);
                }
                let _ = self.iface[fi].set(None);
            }
            Ok(entry) => {
                if self.stop_source_error() {
                    let _ = self.iface[fi].set(None);
                } else if let Err(e) = self.take_entry(fi, own, (input, broken), &entry, key_of) {
                    self.stage::<()>(Stage::UnitIface, Err(e));
                    let _ = self.iface[fi].set(None);
                } else if let Some(iface) = self.iface_of(fid)
                    && let Err(e) = self.trace_unit(fi, &iface, &entry, asked)
                {
                    self.stage::<()>(Stage::UnitIface, Err(e));
                }
            }
            Err(e) => {
                self.stage::<()>(Stage::UnitIface, Err(e));
                let _ = self.iface[fi].set(None);
            }
        }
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
            // ([`Self::iface`]). A unit whose build the job's task does not
            // wait for has none, built or not.
            if u.idx() == fi {
                self.iface_of(u)
            } else if self.may_read(self.table.units[fi].id, job.reads, u) {
                self.iface(u.raw())
            } else {
                None
            }
        };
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
                        unit_stage::dependency(&self.names(), &iface, &modules)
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
            "rank" => unit().map_or_else(none, |u| u.raw().to_string()),
            "deep" => unit()
                .and_then(|u| self.iface_of(u))
                .map_or_else(none, |i| format!("{:032x}", i.deep_hash.0)),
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
    fn serving<R>(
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

    /// The module a use names that does not exist. `None` for a single use
    /// of a name with no parent, which only its interface can judge.
    pub(crate) fn missing_module<'a>(&self, r: &'a hd_project::UseRef) -> Option<&'a str> {
        let gone = |path: &str| self.table.module(path).is_none();
        r.line?;
        if !gone(&r.path) {
            return None;
        }
        let missing = if r.grouped {
            r.path.as_str()
        } else {
            r.path.rsplit_once('.')?.0
        };
        gone(missing).then_some(missing)
    }

    /// What the uses of unit `fi` report when they name nothing, for an
    /// interface this run reused.
    /// Or which of its paths name no module, for a unit it does not build
    /// ([`unit_stage::UnitGoal::Paths`]).
    pub(crate) fn unit_use_diags(
        &self,
        fi: usize,
        goal: unit_stage::UnitGoal,
    ) -> Result<DiagBuf, NotImplemented> {
        let unit = &self.table.units[fi];
        let mut found = DiagBuf::default();
        let job = self.unit_job(fi, goal);
        let [.., uses] = self.front((fi, Reads::Uses), &unit.path, job, &mut |_, _| {})?;
        let uses = uses
            .and_then(|bytes| decode_iface_diags(&bytes))
            .ok_or_else(|| selfhost::resolve_bug(&unit.path, "its use diagnostics do not read"))?;
        self.place_iface_diags(fi, &uses, &mut found);
        Ok(found)
    }

    /// Sets unit `fi`'s interface from the entry the front stage
    /// gave, as a stored entry's is set, and stores the entry. An entry
    /// that does not read is a bug of the stage.
    fn take_entry(
        &self,
        fi: usize,
        own: Hash128,
        (input, broken): (bool, bool),
        entry: &selfhost::UnitEntry,
        key_of: impl FnOnce(&[(String, bool)]) -> Hash128,
    ) -> Result<(), NotImplemented> {
        let unit = &self.table.units[fi];
        let bug =
            |what: &str| selfhost::resolve_bug(&unit.path, &format!("its {what} does not read"));
        let reads = decode_reads(&entry.reads).ok_or_else(|| bug("read list"))?;
        let uses = decode_iface_diags(&entry.use_diags).ok_or_else(|| bug("use diagnostics"))?;
        let mut found = DiagBuf::default();
        self.place_iface_diags(fi, &uses, &mut found);
        *lock(&self.use_found[fi]) = Some(found);
        let key = key_of(&reads);
        let mentions = self
            .iface_hit(fi, &entry.sections, None, Some(&entry.broken))
            .ok_or_else(|| bug("interface entry"))?;
        let m = unit.modules[0].idx();
        self.keep_input(m, |e| &mut e.iface, || entry.sections.to_vec());
        self.keep_input(m, |e| &mut e.mentions, || mentions.clone());
        if broken {
            return Ok(());
        }
        let sections: [&Vec<u8>; 10] = entry.sections.each_ref();
        self.rows
            .record_iface(fi, (own, key), &entry.reads, &sections);
        if !input && let Some(diags) = decode_iface_diags(&entry.sections[1]) {
            self.leave_reused(fi, own, reads, key, diags, &mentions);
        }
        Ok(())
    }

    /// Sets unit `fi`'s interface from what an earlier build left in
    /// [`Packages::reuse`] under its `reads_key` `own`, when the reads its
    /// key was computed over answer the same in this run and each unit
    /// it names has the same deep hash. Whether it did.
    fn take_reused(&self, fi: usize, own: Hash128) -> bool {
        let Some(kept) = self.reused.and_then(|r| r.get(&own)) else {
            return false;
        };
        let unit = &self.table.units[fi];
        let answers = self.read_answers(unit.id, &kept.reads);
        let rows: Vec<(&str, Hash128)> = answers.iter().map(|(m, h)| (m.as_str(), *h)).collect();
        if iface_key(own, &rows) != kept.key {
            return false;
        }
        let same_deep = |(path, deep): &(String, Hash128)| {
            self.table
                .unit_at(path)
                .and_then(|id| self.iface_of(id))
                .is_some_and(|i| i.deep_hash == *deep)
        };
        if !kept.mentions.iter().all(same_deep) {
            return false;
        }
        self.rows.promote_iface(fi, own, kept.key, &kept.encoded);
        let iface = &kept.iface;
        {
            let mut seen = lock(&self.reused_records);
            seen.0 += iface.items.decoded();
            seen.1 += iface.items.decoded_other();
        }
        self.emit_iface_diags(fi, &kept.diags);
        self.note_iface(&unit.path, iface, false);
        self.report_lock().ok(Stage::UnitIface);
        self.iface_index.insert(unit.id, iface);
        let _ = self.iface[fi].set(Some(Arc::clone(iface)));
        true
    }

    /// Leaves unit `fi`'s interface, as this run read or built it, for
    /// the later builds of an empty [`Packages::reuse`] this run fills.
    fn leave_reused(
        &self,
        fi: usize,
        own: Hash128,
        reads: Vec<(String, bool)>,
        key: Hash128,
        diags: IfaceDiags,
        mentions: &[(String, Hash128)],
    ) {
        let Some(left) = &self.reusing else {
            return;
        };
        // A member-local addition is only for the root whose role changes.
        if self.reused.is_some() && self.table.units[fi].package != 0 {
            return;
        }
        let Some(iface) = self.iface_of(self.table.units[fi].id) else {
            return;
        };
        let Some(encoded) = self.rows.keep_iface(&self.table, fi) else {
            return;
        };
        lock(left).insert(
            own,
            ReusedIface {
                reads,
                key,
                iface,
                encoded,
                header: None,
                diags,
                mentions: mentions.to_vec(),
            },
        );
    }

    /// `diags`, reported in unit `fi`'s files, with each span as a
    /// declaration-relative anchor, as an entry stores them.
    pub(crate) fn anchored_diags(&self, fi: usize, diags: &DiagBuf) -> IfaceDiags {
        self.anchored_module_diags(&self.table.units[fi].modules, diags)
    }

    /// [`Self::anchored_diags`] that count their modules in `modules`.
    fn anchored_module_diags(&self, modules: &[ModuleId], diags: &DiagBuf) -> IfaceDiags {
        let module_of = |file: FileId| modules.iter().position(|x| x.raw() == file.raw());
        (0..diags.len())
            .map(|i| {
                let sp = diags.primary[i];
                let m = module_of(sp.file).unwrap_or(0);
                let fixes = diags.fixes[i];
                let fixes = (fixes.start..fixes.start + fixes.len)
                    .filter_map(|f| {
                        let f = f as usize;
                        let edits = diags.edits[diags.fix_edits[f].range()]
                            .iter()
                            .map(|e| {
                                let m = module_of(e.span.file)?;
                                let idx = modules[m].idx();
                                let (anchor, lo, hi) =
                                    edit_anchor(self.span_index(idx), &self.src(idx), e.span);
                                Some((m, anchor, lo, hi, diags.get_text(e.text).to_owned()))
                            })
                            .collect::<Option<Vec<_>>>()?;
                        Some(IfaceFix {
                            title: diags.get_text(diags.fix_title[f]).to_owned(),
                            exact: diags.fix_safety[f] == hd_diag::FixSafety::Exact,
                            edits,
                        })
                    })
                    .collect();
                (
                    m,
                    diags.code[i],
                    diags.severity[i],
                    self.span_index(modules[m].idx()).of_span(
                        &self.src(modules[m].idx()),
                        sp.lo,
                        sp.hi,
                    ),
                    diags.get_text(diags.message[i]).to_owned(),
                    fixes,
                    self.anchor_labels(diags, i),
                )
            })
            .collect()
    }

    fn span_index(&self, m: usize) -> &hd_iface::anchor::SpanIndex {
        self.span_indexes[m].get_or_init(|| hd_iface::anchor::SpanIndex::new(&self.src(m)))
    }

    pub(crate) fn anchor_labels(&self, diags: &DiagBuf, row: usize) -> Vec<IfaceLabel> {
        diags
            .labels(row)
            .iter()
            .map(|(span, message)| IfaceLabel {
                module: self.table.modules[span.file.idx()].path.clone(),
                anchor: self.span_index(span.file.idx()).of_span(
                    &self.src(span.file.idx()),
                    span.lo,
                    span.hi,
                ),
                message: message.clone(),
            })
            .collect()
    }

    pub(crate) fn place_label(&self, label: &IfaceLabel) -> Option<Span> {
        let module = self.table.module(&label.module)?;
        self.span_index(module.idx())
            .resolve(&self.src(module.idx()), &label.anchor)
    }

    /// The run's answer for each read of a read list, for `iface_key`:
    /// the module's unit, whether a use may name it and whether it is
    /// test-only code, and, when the lowering opened its unit's
    /// interface, that interface's deep hash and names hash.
    fn read_answers(&self, fid: UnitId, reads: &[(String, bool)]) -> Vec<(String, Hash128)> {
        reads
            .iter()
            .map(|(m, opened)| {
                let mut k = hd_base::StableHasher::new("iface-read");
                match self.table.unit_of_module(m) {
                    Some(f) => {
                        k.u8(1);
                        k.str(&self.table.units[f.idx()].path);
                        if *opened {
                            let read = f != fid && self.leads_to(fid, f);
                            match self.iface_of(f).filter(|_| read) {
                                Some(i) => {
                                    k.u8(1);
                                    k.hash(i.deep_hash);
                                    k.hash(i.names_hash);
                                }
                                None => k.u8(0),
                            }
                        }
                    }
                    None => k.u8(0),
                }
                k.u8(u8::from(self.table.usable(m)));
                k.u8(u8::from(self.test_only(m)));
                k.u8(self.table.published(m).map_or(2, u8::from));
                (m.clone(), k.finish())
            })
            .collect()
    }

    /// `reads_key(F)` (`crates/hd_cache/DESIGN.md` §5.3): what unit
    /// `fi`'s own source decides of its interface and its uses.
    pub(crate) fn reads_key(&self, fi: usize) -> Hash128 {
        let unit = &self.table.units[fi];
        let apis: Vec<FileApi<'_>> = unit
            .modules
            .iter()
            .map(|m| FileApi {
                module: &self.table.modules[m.idx()].path,
                role: ROLE,
                api_text_hash: self.skim_of(m.idx()).file.api_text_hash,
            })
            .collect();
        let semantic = reads_key(
            self.toolchain,
            self.package_key_of(unit.package),
            &unit.path,
            &apis,
            self.roots_hash(fi),
        );
        let mut key = hd_base::StableHasher::new("iface-own-derivation-facts-v1");
        key.hash(semantic);
        for m in &unit.modules {
            key.hash(self.doc_hash(m.idx()));
        }
        key.finish()
    }

    /// Only attached documentation affects generated metadata
    /// (`FileSkim::doc_hash`).
    fn doc_hash(&self, m: usize) -> Hash128 {
        self.skim_of(m).file.doc_hash
    }

    /// The hash of the use roots of unit `fi`'s modules (`UseRoots`):
    /// what a use's root names, which no read records.
    fn roots_hash(&self, fi: usize) -> Hash128 {
        let mut k = hd_base::StableHasher::new("use-roots");
        for m in &self.table.units[fi].modules {
            let r = self.table.use_roots(*m);
            k.str(&r.pkg);
            k.str(&r.base);
            k.str(&r.floor);
            k.u32(u32_of(r.deps.len()));
            for (name, root) in &r.deps {
                k.str(name);
                k.str(root);
            }
            k.u32(u32_of(r.dev.len()));
            for (name, root, back) in &r.dev {
                k.str(name);
                k.str(root);
                k.u8(u8::from(*back));
            }
            k.u8(r.access as u8);
            self.hash_publication(m.idx(), &mut k);
        }
        k.finish()
    }

    /// Hashes the publication facts module `m`'s uses read
    /// (`module.vis.parent`): for each module of three or more segments
    /// that a use path passes through, or a grouped use names, whether its
    /// parent re-exports it. They decide `private-module`, and no
    /// interface hash holds them: the parent's own text does. Cost:
    /// O(segments) table lookups per use.
    pub(crate) fn hash_publication(&self, m: usize, k: &mut hd_base::StableHasher) {
        let skim = self.skim_of(m);
        let mut fact = |path: &str| {
            if let Some(published) = self.table.published(path) {
                k.str(path);
                k.u8(u8::from(published));
            }
        };
        let paths = skim.refs.iter().map(|r| r.path.as_str());
        for path in paths.chain(skim.test_uses.iter().map(String::as_str)) {
            let ends = path.match_indices('.').map(|(i, _)| i).skip(1);
            for end in ends.chain([path.len()]) {
                fact(&path[..end]);
            }
        }
        // A use of another package's root binds a name through which a body
        // path reaches that package's top-level modules
        // (`module.vis.parent`): each one's fact, O(the package's
        // modules) per such use.
        for r in skim
            .refs
            .iter()
            .filter(|r| !r.grouped && !r.path.contains('.'))
        {
            let Some(root) = self.table.module(&r.path) else {
                continue;
            };
            if self.table.modules[root.idx()].package == self.table.modules[m].package {
                continue;
            }
            for below in self.table.modules_below(&r.path) {
                if !below[r.path.len() + 1..].contains('.') {
                    fact(below);
                }
            }
        }
        let mut child = String::new();
        for r in skim.refs.iter().filter(|r| r.grouped) {
            for (name, _) in &r.names {
                child.clear();
                child.push_str(&r.path);
                child.push('.');
                child.push_str(name);
                fact(&child);
            }
        }
    }

    /// Sets unit `fi`'s interface from the sections of its `iface`
    /// entry and the deep hashes of the units it names: `mentions`, or
    /// else this run's interfaces'. Returns those, if the sections decode.
    /// `built` marks an entry a ported stage gave in this run, and holds
    /// the unit's broken names, which a stored entry never has.
    fn iface_hit(
        &self,
        fi: usize,
        sections: &[impl AsRef<[u8]>],
        mentions: Option<&[(String, Hash128)]>,
        built: Option<&[u8]>,
    ) -> Option<Vec<(String, Hash128)>> {
        let unit = &self.table.units[fi];
        let names = self.names();
        let (blob, dsec) = (sections.first()?.as_ref(), sections.get(1)?.as_ref());
        let blob: Arc<[u8]> = Arc::from(blob);
        // Each item record decodes on first use (#213).
        let (mut items, exports) = hd_iface::decode_lazy(&names, blob.clone())?;
        items.attach_docs(sections.get(8)?.as_ref())?;
        let (Some(diags), Some(rows), Some(private), Some(looped), Some(module_uses)) = (
            decode_iface_diags(dsec),
            sections
                .get(2)
                .and_then(|b| hd_iface::anchor::decode(b.as_ref())),
            sections
                .get(3)
                .and_then(|b| hd_iface::decode_private_names(&names, b.as_ref())),
            sections
                .get(4)
                .and_then(|b| hd_iface::decode_private_names(&names, b.as_ref())),
            sections
                .get(5)
                .and_then(|b| hd_iface::decode_module_uses(b.as_ref())),
        ) else {
            return None;
        };
        let mentions = match mentions {
            Some(m) => m.to_vec(),
            None => match sections.get(7) {
                Some(b) => self.mentioned(b.as_ref())?,
                None => self.mentions(unit.id, &items, &exports)?,
            },
        };
        // The hash of the blob without the impls of private types, when
        // it has any: sixteen bytes, or none.
        let api_blob = sections
            .get(6)
            .and_then(|b| <[u8; 16]>::try_from(b.as_ref()).ok())
            .map(|b| Hash128(u128::from_le_bytes(b)));
        // The part a unit reads without naming this one, and the units
        // whose functions it names: a section every entry has.
        let (transitive, value_units) = decode_transitive(sections.get(9)?.as_ref())?;
        let mut iface = hd_iface::unit_iface(
            &unit.path,
            items,
            exports,
            blob,
            api_blob,
            &mentions,
            module_uses,
        );
        iface.spans = spans_of(&iface.items, &rows);
        iface.private_names = private.into_iter().collect();
        iface.loop_names = looped.into_iter().collect();
        iface.names_hash = names_hash(sections.get(3)?.as_ref(), sections.get(4)?.as_ref());
        iface.visible_hash = transitive;
        iface.value_units = value_units;
        if let Some(broken) = built {
            let broken = hd_iface::decode_private_names(&names, broken)?;
            iface.set_broken(&names, broken, &mentions);
        }
        self.emit_iface_diags(fi, &diags);
        self.note_iface(&unit.path, &iface, built.is_some());
        self.report_lock().ok(Stage::UnitIface);
        self.iface_index.insert(unit.id, &iface);
        let _ = self.iface[fi].set(Some(Arc::new(iface)));
        Some(mentions)
    }

    /// Reads unit `fi` from the session when it is an earlier REPL
    /// input's ([`Session::inputs`]): its interface, its header findings,
    /// its init order (one module, so no cycle) and its module's check,
    /// with no task, no key and no store read. Whether it did.
    pub(crate) fn read_kept(&self, fi: usize) -> bool {
        let Some(kept) = self.kept_unit(fi) else {
            return false;
        };
        let (Some(iface), Some(mentions), Some(uses), Some(check)) = (
            kept.iface.as_deref(),
            kept.mentions.as_deref(),
            (kept.header.as_ref())
                .and_then(|h| h.first())
                .and_then(|b| decode_iface_diags(b)),
            kept.check.as_deref(),
        ) else {
            return false;
        };
        if self.iface_hit(fi, iface, Some(mentions), None).is_none() {
            return false;
        }
        self.report_lock().ok(Stage::HeaderCheck);
        self.emit_iface_diags(fi, &uses);
        let _ = self.init_runs[fi].set(Vec::new());
        self.report_lock().ok(Stage::InitOrder);
        let m = self.table.units[fi].modules[0].idx();
        self.report_lock().ok(Stage::ModulePrep);
        self.read_check(m, check, CheckInput::Full);
        true
    }

    fn note_iface(&self, path: &str, iface: &UnitIface, built: bool) {
        let mut c = lock(&self.counters);
        if built {
            c.ifaces_built.push(path.to_owned());
        }
        c.deep_hashes.insert(path.to_owned(), iface.deep_hash);
        c.iface_blobs
            .insert(path.to_owned(), hd_base::hash128(&iface.blob));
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

    /// Whether this run builds unit `f`: a REPL input's build builds the
    /// units the input's closure holds (`cli.repl.uses.other`), so a
    /// broken module it never reaches does not stop it, and those of
    /// the runtime's, which the compiler roots after an entry
    /// (`RT_SOURCE`); every other run builds them all.
    pub(crate) fn builds(&self, f: UnitId) -> bool {
        let scoped = self
            .check_scope
            .get()
            .and_then(Option::as_ref)
            .is_none_or(|(_, units)| units[f.idx()]);
        scoped
            && self
                .repl_scope
                .get_or_init(|| {
                    let m = self.repl_inputs.input?;
                    Some(
                        self.reach_mask(
                            std::iter::once(self.table.modules[m].unit)
                                .chain(self.rt_units())
                                .chain(self.language_units().iter().copied()),
                        ),
                    )
                })
                .as_ref()
                .is_none_or(|s| s[f.idx()])
    }

    /// The units of [`rt_roots`], the hd the compiler roots after an
    /// entry, when the run's std has them.
    fn rt_units(&self) -> impl Iterator<Item = UnitId> + '_ {
        rt_roots(&self.table, self.checked(), self.report())
            .map(|m| self.table.modules[m.idx()].unit)
    }

    /// Whether this run builds module `m`: a module of a unit it builds,
    /// which a REPL input's build also reached ([`repl_texts`]). A module
    /// of such a unit that the input does not reach is empty for the run,
    /// as are its items.
    pub(crate) fn builds_module(&self, m: usize) -> bool {
        self.builds(self.table.modules[m].unit)
            && self.reached.as_ref().is_none_or(|r| r[m])
            && self
                .check_scope
                .get()
                .and_then(Option::as_ref)
                .is_none_or(|(reach, _)| reach[m])
    }

    /// A narrowed run's scope: per module, whether the run reaches it, and
    /// the units it builds. `None` when the run checks the whole package.
    /// `hd check FILE` ([`Packages::check_roots`]) reaches through `use`s
    /// from FILE's modules, `tests:` blocks included, as it filters its
    /// output, and builds the reached modules' unit closures. A program
    /// checks only the root package's modules its entry reaches through
    /// `use`s (`cli.exe.reach`). Dependency interfaces are limited to the
    /// real-use closure plus fixed language providers and runtime roots;
    /// unscoped checks still include every module of the root package.
    /// Cost: one walk over reached modules' uses, including fixed implicit roots.
    pub(crate) fn check_scope(&self) -> Option<(Vec<bool>, Vec<bool>)> {
        let n = self.table.modules.len();
        let file_of = |m: usize| &self.table.files[self.table.modules[m].file.idx()];
        let program = match &self.goal {
            Goal::Program { entry } | Goal::Scenario { entry, .. } => {
                let path = format!("{}.{entry}", hd_project::package_ident(&self.package));
                Some(
                    self.table
                        .modules
                        .iter()
                        .position(|module| module.path == path)?,
                )
            }
            // The engine's entry is a std module, whose units reach the rest.
            Goal::Engine => Some(
                self.table
                    .modules
                    .iter()
                    .position(|module| module.path == ENGINE_MODULE)?,
            ),
            _ => None,
        };
        let mut stack: Vec<usize> = if let Some(entry) = program {
            vec![entry]
        } else {
            match self.check_roots.as_ref().filter(|_| self.analyze()) {
                Some(roots) => (0..n).filter(|&m| roots.contains(file_of(m))).collect(),
                None => (0..n)
                    .filter(|&m| self.table.modules[m].package == 0)
                    .collect(),
            }
        };
        // These are implicit program roots even when std is the root
        // package itself. No package needs an all-interfaces exception.
        if program.is_some() {
            stack.extend(language_modules(&self.table));
            stack.extend(rt_roots(&self.table, self.checked(), self.report()).map(ModuleId::idx));
        }
        let mut reach = vec![false; n];
        while let Some(m) = stack.pop() {
            if std::mem::replace(&mut reach[m], true)
                || (program.is_some() && self.table.modules[m].package != 0)
            {
                continue;
            }
            let s = self.skim_of(m);
            let tests = if program.is_some() {
                &[][..]
            } else {
                &s.test_uses[..]
            };
            stack.extend(
                s.uses
                    .iter()
                    .chain(tests)
                    .filter_map(|u| self.table.module_of_use(u))
                    .map(ModuleId::idx),
            );
        }
        let starts: Vec<UnitId> = (0..n)
            .filter(|&m| reach[m])
            .flat_map(|m| self.module_units(m))
            .chain(self.rt_units())
            .chain(self.language_units().iter().copied())
            .collect();
        let units = self.reach_mask(starts);
        for (m, module) in self.table.modules.iter().enumerate() {
            reach[m] |= module.package != 0;
        }
        Some((reach, units))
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
            for (path, _) in entries.mentions.iter().flatten() {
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
