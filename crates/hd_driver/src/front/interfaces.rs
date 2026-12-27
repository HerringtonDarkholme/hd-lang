//! What a job of the front stage asks while it runs, the interfaces that the run
//! holds, and what a REPL session keeps of its inputs.

use super::{
    Arc, CacheSection, CheckInput, EntryKind, Found, Goal, Hash128, HeldIface, InputEntries,
    ModuleId, Mutex, Names, NotImplemented, ReplInputs, Run, Stage, UnitId, UnitIface, UnitJob,
    Writer, lock, rows, selfhost, skims, u32_of, unit_stage,
};
use crate::unit_stage::UnitGoal;

impl Run<'_> {
    /// The answer to a request of a job in the front stage
    /// (`crates/hd_iface/DESIGN.md` §4.13). The first word is the question,
    /// and what the job tells the driver follows its first line.
    pub(super) fn unit_answer<'a>(&'a self, job: &mut UnitJob<'a>, request: &[u8]) -> Vec<u8> {
        let line = request.split(|b| *b == b'\n').next().unwrap_or_default();
        let told = request.get(line.len() + 1..).unwrap_or_default();
        let line = String::from_utf8_lossy(line);
        let (question, key) = line.split_once(' ').unwrap_or((&line, ""));
        let held = || (self.table.unit_at(key)).and_then(|u| Some((u, self.held(u)?)));
        if let Some(answer) = self.editor_answer(question, key) {
            return answer;
        }
        if let Some(answer) = self.check_answer(job, &line, told) {
            return answer;
        }
        if let Some(answer) = self.made(&line, told) {
            return answer;
        }
        if let Some(answer) = self.hosts_answer(question, key) {
            return answer;
        }
        let answer = match question {
            "project" => return self.project(),
            "flow" | "joint" => return self.part_of(question, key),
            "lines" => return self.code_lines(key),
            "binds" => return self.session_binds(key),
            // The items that a unit's interface declares, and their anchors.
            "anchors" => {
                return held().map_or_default(|(_, iface)| {
                    let mut w = Writer::default();
                    w.blob(&iface.sections[0]);
                    w.bytes.extend_from_slice(&iface.sections[2]);
                    w.bytes
                });
            }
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
            // Std's import index, which this asked it to build.
            "index" if !told.is_empty() => {
                self.keep_index(told);
                job.index = None;
                return Vec::new();
            }
            // The index, or nothing for a job that is to build it.
            "index" => loop {
                if let Some(rows) = self.held_index() {
                    return rows.to_vec();
                }
                if let Some(claim) = self.index_job.claim() {
                    job.index = Some(claim);
                    return Vec::new();
                }
                self.index_job.wait();
            },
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
            "loose" => return units_from(&self.loose, key),
            // Those that no job is left of, from the place `key` on.
            "settled" => return units_from(&self.looping.settled, key),
            "deep" => held().map_or_else(|| "-".to_owned(), |(_, i)| format!("{:032x}", i.deep.0)),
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

    /// Holds what a job tells of the row that it made (`Front.made` of
    /// `selfhost/src/front.hd`), until the loop has the run take it.
    fn made(&self, line: &str, told: &[u8]) -> Option<Vec<u8>> {
        let (what, unit) = line.rsplit_once(' ')?;
        let unit = unit.parse().ok().filter(|u| *u < self.built.len())?;
        match what {
            "made 1" => self.rows.make(rows::Kind::Interface, unit, told.into()),
            "made 2" => self.rows.make(rows::Kind::Header, unit, told.into()),
            "broken" => *lock(&self.built[unit]) = Some(told.to_vec()),
            _ => return None,
        }
        Some(Vec::new())
    }

    /// Module `m`'s file for the instance whose job is `job`: its text to
    /// parse, or the parse another instance made.
    fn source<'a>(&'a self, m: usize, job: &mut UnitJob<'a>) -> Vec<u8> {
        use selfhost::{Wanted, source};
        let text = &self.texts[m];
        match self.files.source(m, text) {
            skims::Source::Parse(None) => source(text, Wanted::No),
            skims::Source::Parse(parsing) => {
                job.parsing = parsing;
                source(text, Wanted::Yes)
            }
            skims::Source::Columns(answer) => answer,
        }
    }

    /// `run` in an instance of the front stage, with what answers the requests
    /// of its job.
    pub(crate) fn serving<R>(
        &self,
        run: impl FnOnce(
            &mut selfhost::Held<'_>,
            &mut dyn FnMut(&[u8]) -> Vec<u8>,
        ) -> Result<R, NotImplemented>,
    ) -> Result<R, NotImplemented> {
        let mut instance = self.files.stages.hold()?;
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
        let mut job = UnitJob::default();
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

    /// The rows of the import index that a run or the store holds. The front
    /// stage asks while its own job runs, so this starts no job. The stage
    /// builds a missing index itself.
    fn held_index(&self) -> Option<&[u8]> {
        self.host.std.held_import_index().or_else(|| {
            self.index_entry
                .get_or_init(|| self.stored_index())
                .as_deref()
        })
    }

    fn stored_index(&self) -> Option<CacheSection> {
        let key = self.index_key();
        let Some(sections) = self.fetch(EntryKind::Graph, key) else {
            // No other build waits for this one's: each makes its own.
            self.host.store.abandon(EntryKind::Graph, &key);
            return None;
        };
        sections.into_iter().next()
    }

    /// Keeps the index the front stage built, for this run, later ones and
    /// the store.
    fn keep_index(&self, rows: &[u8]) {
        self.host.std.keep_import_index(rows.into());
        self.put(EntryKind::Graph, self.index_key(), &[rows]);
    }

    /// Reports what the uses of unit `fi` were found to, `uses`, found under
    /// `key`, and leaves it for later builds beside the interface of the key
    /// `own`.
    pub(crate) fn report_uses(
        &self,
        fi: usize,
        uses: &CacheSection,
        (own, key): (Hash128, Hash128),
    ) {
        self.found(Found::Unit, fi, uses, true);
        // The bytes alone, without the record they are in.
        if let Some(left) = &self.reusing
            && let Some(left) = lock(left).get_mut(&own)
        {
            left.header = Some((key, rows::row(&[uses])));
        }
        let m = self.table.units[fi].modules[0].idx();
        self.keep_input(m, |e| &mut e.header, || uses.to_vec());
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
        self.found(Found::Unit, fi, &iface.sections[1], true);
        lock(&self.counters)
            .deep_hashes
            .insert(self.table.units[fi].path.clone(), iface.deep);
        if iface.loose {
            lock(&self.loose).push(u32_of(fi));
        }
        // This run's names, not those of the run that built it.
        let _ = self.iface[fi].set(Some(HeldIface {
            made: Arc::default(),
            ..iface.clone()
        }));
        self.found(Found::Unit, fi, uses, true);
        let m = self.table.units[fi].modules[0].idx();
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

    /// Whether this run builds module `m`. A run of one entry, or a check of
    /// some files, builds what they reach, and a REPL input's what the input
    /// does (`cli.repl.uses.other`), so a broken module that it never reaches
    /// does not stop it. A module of a unit it builds that it does not reach
    /// is empty for the run, as are its items. Every other run builds them all.
    pub(crate) fn builds_module(&self, m: usize) -> bool {
        (self.looping.modules.get()).is_some_and(|modules| modules[m])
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
            let parses = self.clean[m].get() != Some(&false);
            if module.package != 0 || !parses || self.iface_of(module.unit).is_none() {
                continue;
            }
            let fi = module.unit.idx();
            let mid = [ModuleId::from_raw(u32_of(m))];
            let tests = self.role(m) == "test";
            let job = unit_stage::job(UnitGoal::Scope, fi, &mid, tests);
            let given = self.serving(|instance, serve| instance.resolve(&module.path, job, serve));
            if let Some([Some(scope), ..]) = self.stage(Stage::ModulePrep, given) {
                out.push((module.path.clone(), scope));
            }
        }
        out
    }
}

/// The places of `units` from the one that `key` says on, for an instance that
/// has those before it.
fn units_from(units: &Mutex<Vec<u32>>, key: &str) -> Vec<u8> {
    let units = lock(units);
    let from = key.parse().unwrap_or(usize::MAX).min(units.len());
    let mut w = Writer::default();
    units[from..].iter().for_each(|u| w.u32(*u));
    w.bytes
}

/// The unit interface of `path` that `held` encodes.
fn read_iface(names: &Names<'_>, path: &str, held: &HeldIface) -> Option<UnitIface> {
    let [blob, _, _, private, looped, uses, docs, _] = &held.sections[..] else {
        return None;
    };
    let whole = blob.range.clone();
    let (mut items, exports) = hd_iface::decode_lazy_in(names, Arc::clone(&blob.bytes), whole)?;
    items.attach_docs(docs)?;
    let rows = |bytes: &[u8]| {
        Some(
            hd_iface::decode_private_names(names, bytes)?
                .into_iter()
                .collect(),
        )
    };
    let uses = hd_iface::decode_module_uses(uses)?;
    let mut iface = hd_iface::unit_iface(path, items, exports, uses);
    iface.private_names = rows(private)?;
    iface.loop_names = rows(looped)?;
    iface.broken_names = rows(&held.broken)?;
    Some(iface)
}
