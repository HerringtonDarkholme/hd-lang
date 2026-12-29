//! What a job of the front stage asks while it runs, the interfaces that the run
//! holds, and what a REPL session keeps of its inputs.

use super::{
    Arc, CheckOut, EntryKind, Found, Goal, Hash128, HeldIface, InputEntries, Mutex, NotImplemented,
    Reader, Run, Stage, UnitId, UnitJob, Writer, lock, rows, selfhost, skims, u32_of,
};

impl Run<'_> {
    /// The answer to a request of a job in the front stage
    /// (`docs/compiler/resolution.md` §4.13). The first word is the question,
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
            "parts" => return self.parts_answer(key),
            "newlines" => {
                let nl = key
                    .parse::<usize>()
                    .ok()
                    .and_then(|m| self.skim.get(m)?.newlines.as_deref());
                return nl.map_or_default(|bytes| {
                    let mut w = Writer::default();
                    w.u8(1);
                    w.blob(bytes);
                    w.bytes
                });
            }
            "lines" => {
                let module = key.parse::<usize>().ok().and_then(|m| self.skim.get(m));
                return module.map_or_default(|skim| skim.code_lines.clone());
            }
            "binds" => return crate::Session::answer(self.session, "binds", key),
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
                    let [blob, _, _, private, looped, uses, ..] = &iface.sections[..] else {
                        return Vec::new();
                    };
                    let rows = [&**private, &**looped, &*iface.broken, &**uses];
                    let modules: Vec<&str> = (self.table.units[u.idx()].modules.iter())
                        .map(|m| self.table.modules[m.idx()].path.as_str())
                        .collect();
                    let names: usize = modules.iter().map(|m| size_of::<u32>() + m.len()).sum();
                    let rest: usize = rows.iter().map(|rows| rows.len()).sum();
                    // One allocation: beside them, the lengths of the blob and
                    // of the names, and the hash.
                    let mut w = Writer::default();
                    w.bytes.reserve_exact(blob.len() + rest + names + 24);
                    w.blob(blob);
                    for rows in rows {
                        w.bytes.extend_from_slice(rows);
                    }
                    w.len_of(&modules);
                    for m in modules {
                        w.str(m);
                    }
                    w.hash(iface.deep);
                    w.bytes
                });
            }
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
                    .map_or_default(|m| self.check_part(m.idx(), CheckOut::BINDINGS).to_vec());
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

    /// The rows of the import index that a run or the store holds.
    fn held_index(&self) -> Option<&[u8]> {
        self.host.std.held_import_index().or_else(|| {
            self.index_entry
                .get_or_init(|| {
                    let key = self.index_key();
                    let Some(sections) = self.fetch(EntryKind::Graph, key) else {
                        self.host.store.abandon(EntryKind::Graph, &key);
                        return None;
                    };
                    sections.into_iter().next()
                })
                .as_deref()
        })
    }

    /// Keeps the index the front stage built, for this run, later ones and
    /// the store.
    fn keep_index(&self, rows: &[u8]) {
        self.host.std.keep_import_index(rows.into());
        self.put(EntryKind::Graph, self.index_key(), &[rows]);
    }

    /// The interface of unit `f`, as this run holds it.
    pub(crate) fn held(&self, f: UnitId) -> Option<&HeldIface> {
        self.iface.get(f.idx())?.get()?.as_ref()
    }

    /// Reads unit `fi` from the session when it is an earlier REPL
    /// input's ([`Session::inputs`]): its interface, its header findings,
    /// its init order (one module, so no cycle) and its module's check,
    /// with no task, no key and no store read. Whether it did.
    pub(crate) fn read_kept(&self, fi: usize) -> bool {
        let [m] = self.table.units[fi].modules.as_slice() else {
            return false;
        };
        let Some(n) = self.repl_number(m.idx()) else {
            return false;
        };
        let kept = match self.goal {
            Goal::ReplInput { .. } if !self.repl_inputs.builds(n) => {
                self.session.and_then(|s| s.inputs.get(&n))
            }
            _ => None,
        };
        let Some(kept) = kept else {
            return false;
        };
        let (Some(iface), Some(uses), Some(check)) =
            (&kept.iface, &kept.header, kept.check.as_ref())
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
        let _ = self.iface[fi].set(Some(iface.clone()));
        self.found(Found::Unit, fi, uses, true);
        self.hold_entry(m.idx(), Arc::clone(check), None);
        true
    }

    /// The number of the REPL input module `m` is, if it is one
    /// ([`Goal::ReplInput`]).
    pub(crate) fn repl_number(&self, m: usize) -> Option<u32> {
        self.repl_inputs.numbers[m]
    }

    /// Whether this run builds module `m`.
    pub(crate) fn builds_module(&self, m: usize) -> bool {
        (self.looping.modules.get()).is_some_and(|modules| modules[m])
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
    /// module's own declarations and the names its `use`s bind, in one job.
    pub(crate) fn doc_scopes(&self) -> Vec<(String, Vec<u8>)> {
        let modules: Vec<u32> = (self.table.modules.iter().enumerate())
            .filter(|&(m, module)| {
                module.package == 0
                    && self.clean[m].get() != Some(&false)
                    && self.held(module.unit).is_some()
            })
            .map(|(m, _)| u32_of(m))
            .collect();
        if modules.is_empty() {
            return Vec::new();
        }
        let mut job = Writer::default();
        job.bytes.extend_from_slice(b"scopes\n");
        job.len_of(&modules);
        for m in modules {
            job.u32(m);
        }
        let given = self.serving(|instance, serve| instance.resolve("scopes", job.bytes, serve));
        let Some([Some(answer), ..]) = self.stage(Stage::ModulePrep, given) else {
            return Vec::new();
        };
        let mut r = Reader::new(&answer);
        let out = (0..r.count())
            .map(|_| (r.str().to_owned(), r.blob().to_vec()))
            .collect();
        if r.ok() && r.at_end() {
            return out;
        }
        let bug = NotImplemented::bug(Stage::ModulePrep, "the scopes of the modules do not read");
        self.stage::<()>(Stage::ModulePrep, Err(bug));
        Vec::new()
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
