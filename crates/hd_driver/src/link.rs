//! The link of a program: one linear-memory module from collection's output
//! and the owned bodies of its instances. The link itself is one job of the
//! code stage (`selfhost/src/link/program.hd`); this is the driver's side: the
//! job, the entries of the unit store that it asks for (#2423,
//! `crates/hd_wasm/DESIGN.md` §23.41), the requests to the emitter, which hold
//! bodies that the driver has, and what a REPL session keeps of it.
//!
//! An entry's key is `unit`; its sections are the instances that the unit's
//! emission read, the types it names, the unit, and what the emission read of
//! other bodies (`own::reads`). The stage reads the first three.

use std::cell::RefCell;

use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, Hash128, HashMap, InstId, Limit, NotImplemented, Stage, StageResult};
use hd_cache::EntryKind;
use hd_host_abi::c::Table;
use hd_mono::Sub;
use hd_tir::{Body, BodyKind, NONE, SourceAt, u32_of};
use hd_types::wire::{TableWriter, Told};

use super::collect_stage::Rows;
use super::opt_answers::Question;
use super::opt_stage::Message;
use super::selfhost::{self, Asked, Crew, StageRunner, recording::Recording};
use super::table_stage::{CalleeBody, OfLink};
use super::unit_decls::Decls;
use super::{
    CacheSection, CollectOut, Env, Goal, HostTargets, ProgramTables, Run, Session, lock, own, work,
};

impl Run<'_> {
    /// `link`: one linear-memory module from collection's output and every
    /// instance's TIR body.
    pub(super) fn link(&self) {
        let Some(p) = self.program.get() else {
            return;
        };
        // A link of a session, a mapped build or a fixture is not stored.
        let stored = !self.map_instructions
            && self.session.is_none()
            && !matches!(self.goal, Goal::Fixture { .. });
        if let Some(chunks) = self.chunk_collects.get() {
            // Each chunk links its own copy of the code its cases share, from
            // the owned bodies the run holds once; the chunks link at once.
            let numbered: Vec<_> = chunks.iter().enumerate().collect();
            let built = hd_sched::par_map(&numbered, |&(k, c)| self.link_program(p, c, k));
            let Some(wasm) = built.into_iter().collect::<Option<Vec<Vec<u8>>>>() else {
                return;
            };
            let cases = self.chunk_cases.get().map_or(&[][..], Vec::as_slice);
            let manifest: Vec<u8> = cases.iter().flat_map(|n| n.to_le_bytes()).collect();
            let mut sections: Vec<&[u8]> = vec![&manifest];
            sections.extend(wasm.iter().map(Vec::as_slice));
            if let Some(c) = chunks.first() {
                self.put(EntryKind::Link, c.prog_key, &sections);
            }
            let _ = self.chunk_wasm.set(wasm);
            return;
        }
        let Some(c) = self.collect.get() else {
            return;
        };
        let Some(wasm) = self.link_program(p, c, 0) else {
            return;
        };
        if stored {
            // A test program that may split leads with its chunks' case
            // counts: none for one program.
            let sections: &[&[u8]] = if self.test_chunks.is_some() {
                &[&[], &wasm]
            } else {
                &[&wasm]
            };
            self.put(EntryKind::Link, c.prog_key, sections);
        }
        let _ = self.wasm.set(wasm);
    }

    /// A stored link `sections` ([`Self::link`]) as this run's program or
    /// chunks; false when they do not decode, and the program is linked.
    pub(super) fn linked(&self, sections: &[CacheSection]) -> bool {
        if self.test_chunks.is_none() {
            let Some(w) = sections.first() else {
                return false;
            };
            let _ = self.wasm.set(w.to_vec());
            return true;
        }
        let Some((manifest, wasm)) = sections.split_first() else {
            return false;
        };
        let (counts, rest) = manifest.as_chunks::<4>();
        if !rest.is_empty() || (counts.is_empty() && wasm.len() != 1) {
            return false;
        }
        if counts.is_empty() {
            let _ = self.wasm.set(wasm[0].to_vec());
            return true;
        }
        if counts.len() != wasm.len() {
            return false;
        }
        let _ = self
            .chunk_cases
            .set(counts.iter().map(|c| u32::from_le_bytes(*c)).collect());
        let _ = self
            .chunk_wasm
            .set(wasm.iter().map(|w| w.to_vec()).collect());
        true
    }

    /// The program `c` links to, chunk `chunk` of a test program that is split,
    /// or `None` once a stop is reported.
    fn link_program(&self, p: &ProgramTables, c: &CollectOut, chunk: usize) -> Option<Vec<u8>> {
        self.with_env(p, |env| {
            let c_tables = self.c_link_tables();
            // The contract of the engine is that of the values which the host
            // gives the entry. A returned handle and an unused declaration are
            // none. No work for fixed targets or host-free packages.
            let features = if self.host_contract_key.is_some()
                && self.features != HostTargets::fixed(self.features.default)
            {
                self.features
                    .for_module(c.collected.traits.iter().filter_map(|&def| {
                        self.host_index.get(&self.package_trait_path(def)?)?;
                        Some(c_tables.contains_key(&def))
                    }))
            } else {
                self.features.default
            };
            #[cfg(feature = "testing")]
            {
                let t = &c.collected.table;
                let names = self.names();
                let body = |id| self.collected_body(p, &c.collected, id);
                let bodies = || {
                    c.order
                        .iter()
                        .filter_map(|&id| match t.sub[id.idx()] {
                            Sub::Body(sub) => {
                                let path = names.path(t.item[id.idx()]);
                                Some((format!("{path}#{sub}"), body(id)?))
                            }
                            Sub::Adapter => None,
                        })
                        .collect()
                };
                own::test_hooks::observe_prices(env, bodies);
            }
            work::emission();
            let link = Link::new(self, (p, env), (c, chunk), &c_tables, features);
            let made = self.stage(Stage::Link, link.make())?;
            // A session's build always links: a REPL input over earlier
            // modules imports them.
            if let Some(session) = self.session {
                // With the entries of the inputs it built, so the next
                // input's build reads them instead of building them
                // again (`Run::read_kept`).
                let mut inputs = std::mem::take(&mut *lock(&self.input_entries));
                let (names, impls) = self.session_names(&mut inputs);
                let earlier = session.linked.clone().unwrap_or_default();
                let _ = self.session_added.set(Session {
                    linked: Some(earlier.with(made.form, &c.collected.inits)),
                    inputs,
                    names,
                    impls,
                });
            }
            if self.map_instructions {
                let _ = self.instruction_origins.set(made.functions);
            }
            Some(made.wasm)
        })
    }
}

/// The version of the link's job (`pkg.link.program`).
const JOB: u32 = 2;

/// The bits of its flags word.
mod flags {
    /// Code outside the module may call any function and write any binding.
    pub(super) const OPEN: u32 = 1;
    /// A tool asks what each function holds.
    pub(super) const TOOLS: u32 = 1 << 1;
    /// A checked build audits its counts.
    pub(super) const AUDITS: u32 = 1 << 2;
    /// It is one input of a REPL session.
    pub(super) const INPUT: u32 = 1 << 3;
    /// The engine has wide arithmetic.
    pub(super) const WIDE: u32 = 1 << 4;
    /// The store keeps its units.
    pub(super) const STORES: u32 = 1 << 5;
    /// Each stored unit is emitted again and compared.
    pub(super) const COMPARES: u32 = 1 << 6;
    /// The engine keeps the machine code of each function by its code.
    pub(super) const KEEPS_CODE: u32 = 1 << 7;
}

/// The version of a request to the emitter (`pkg.emit.request`).
const REQUEST_VERSION: u32 = 22;

/// What a question of the job is, in its last byte (`pkg.link.host`).
const PARTS: u8 = 1;
const GET: u8 = 2;
const PUT: u8 = 3;
const EMIT: u8 = 4;
const REQUEST: u8 = 5;
const KEEP: u8 = 6;
const INNER: u8 = 7;
const ASKED: u8 = 8;
const MADE: u8 = 9;
const KEEP_MADE: u8 = 10;

/// Why the job makes no module (`pkg.link.units`' `Why`).
const EMITTER: u8 = 0;
const LINKER: u8 = 1;
const VALUE_SIZE: u8 = 2;
const LANE_COUNT: u8 = 3;
const VECTOR: u8 = 4;

/// What the job made.
struct Linked {
    wasm: Vec<u8>,
    functions: Vec<hd_wasm::FunctionOrigins>,
    /// The linker's form of what a session's modules define, with this one.
    form: Vec<u8>,
}

/// One program's link: the job of the code stage that makes its module, and
/// what the stage asks meanwhile (`pkg.link.program`). It decides which units
/// come from the store and which are emitted, and their keys.
struct Link<'r, 'a> {
    run: &'r Run<'a>,
    p: &'r ProgramTables,
    env: &'r Env<'r>,
    c: &'r CollectOut,
    /// Which part it is of a test program that is split.
    chunk: usize,
    /// The table of each host trait whose provider is a C library's.
    c_tables: &'r HashMap<DefId, Table>,
    flags: u32,
    /// The distinct bodies that the instances run, each with the first of
    /// those, and which one each instance runs, by its row, or `NONE`.
    bodies: Vec<(&'r Body, InstId)>,
    body_of: Vec<u32>,
}

impl<'r, 'a> Link<'r, 'a> {
    /// Cost: one look at each instance.
    fn new(
        run: &'r Run<'a>,
        (p, env): (&'r ProgramTables, &'r Env<'r>),
        (c, chunk): (&'r CollectOut, usize),
        c_tables: &'r HashMap<DefId, Table>,
        features: hd_wasm::WasmFeatures,
    ) -> Self {
        let fixture = matches!(run.goal, Goal::Fixture { .. });
        let session = run.session.is_some();
        // A session, a fixture and a build of std itself, whose std is not the
        // toolchain's, share no unit.
        let stores = !session && !fixture && run.package != "std";
        // A link of a session or a fixture is not audited.
        let audits = cfg!(feature = "checked-report")
            && run.report()
            && !fixture
            && !session
            && !run.repl_inputs.joined;
        let flags = [
            (session || run.repl_inputs.joined, flags::OPEN),
            (run.map_instructions, flags::TOOLS),
            (audits, flags::AUDITS),
            (session, flags::INPUT),
            (features.wide_arithmetic, flags::WIDE),
            (stores, flags::STORES),
            (stores && run.verifies_cache_hits(), flags::COMPARES),
            // Wasmtime's code cache does (`hd_run_wasmtime::code_cache`), and
            // its features are those with wide arithmetic.
            (features.wide_arithmetic && !session, flags::KEEPS_CODE),
        ];
        let table = &c.collected.table;
        let mut bodies = Vec::new();
        let mut body_of = vec![NONE; table.item.len()];
        let mut at = HashMap::default();
        for &id in &c.order {
            // An adapter that forwards to its target runs no body.
            let adapter = matches!(table.sub[id.idx()], Sub::Adapter);
            if adapter && !c.collected.instance_bodies.contains_key(&id) {
                continue;
            }
            let Some(body) = run.collected_body(p, &c.collected, id) else {
                continue;
            };
            body_of[id.idx()] = *at.entry(std::ptr::from_ref(body)).or_insert_with(|| {
                bodies.push((body, id));
                u32_of(bodies.len() - 1)
            });
        }
        Link {
            run,
            p,
            env,
            c,
            chunk,
            c_tables,
            flags: (flags.into_iter())
                .filter(|&(on, _)| on)
                .fold(0, |all, (_, bit)| all | bit),
            bodies,
            body_of,
        }
    }

    fn on(&self, flag: u32) -> bool {
        self.flags & flag != 0
    }

    /// Runs the job in an instance of the code stage.
    ///
    /// Cost: the job, one copy of each question and of its answer, and one of
    /// the units' bytes, which the jobs of its crew are cut from.
    fn make(&self) -> StageResult<Linked> {
        let threads = hd_sched::map_width();
        // Two workers a thread, so that a slow core leaves no thread idle for
        // long. Alone, the instance that links does all the work itself.
        let workers = if threads == 1 { 1 } else { 2 * threads };
        let runner = selfhost::code().map_err(|why| failed(&why))?;
        let (job, told) = self.job(workers)?;
        let callee = |row| self.callee(row);
        let mut serves = Serves {
            link: self,
            runner,
            asks: Talk::new(self, &callee, told),
            inner: None,
            callee: &callee,
            kept: (workers > 1 || self.on(flags::STORES)).then(Vec::new),
            crew: Crew::new(runner, workers),
            failed: None,
        };
        let mut stage = runner.code().map_err(|why| failed(&why))?;
        let span = hd_base::trace::span("phase", || "link: program".to_owned());
        let answer = selfhost::answer(&mut *stage, Asked::Link, job, &mut |question| {
            serves.answer(question)
        });
        drop(span);
        // A question with no answer is why the job made nothing.
        if let Some(failed) = serves.failed {
            return Err(failed);
        }
        self.read(answer.map_err(|why| failed(&why))?)
    }

    /// The job for `workers` instances (`read_job` of `pkg.link.program`), and
    /// the types that it tells.
    ///
    /// Cost: one hash of each distinct body, a row for each declaration, and
    /// one copy of the program's file.
    fn job(&self, workers: usize) -> StageResult<(Vec<u8>, Told)> {
        let (run, c) = (self.run, &self.c.collected);
        let settings = self.env.opt_settings(false);
        let mut told = Told::default();
        let mut w = Message::new(&mut told);
        w.u32(JOB);
        w.blob(&settings);
        let result = |rows: &mut Rows<'_>| {
            rows.def(run.known.result);
            Some(())
        };
        self.env
            .rows(&mut w, result)
            .ok_or_else(|| failed("a type has no wire form"))?;
        w.u32(self.flags);
        w.u32(u32_of(workers));
        w.hash(self.fingerprint());
        w.hash(self.program());
        let session = run.session.and_then(|s| s.linked.as_ref());
        w.blob(session.map_or(&[], hd_wasm::Session::form));
        w.len_of(&self.c.order);
        for id in &self.c.order {
            w.u32(id.raw());
        }
        w.len_of(&self.body_of);
        for &body in &self.body_of {
            w.u32(body);
        }
        self.write_bodies(&mut w);
        w.blob(&c.file);
        Ok((w.finish(), told))
    }

    /// What every unit's key holds of the build: the toolchain, the pipeline,
    /// the profile and the root's settings. Not the program's declarations:
    /// a unit is keyed on the ones it reaches.
    fn fingerprint(&self) -> Hash128 {
        let mut h = hd_base::StableHasher::new("emit-unit-run-v4");
        self.run.hash_run_settings(&mut h);
        h.u32(self.flags & !(flags::COMPARES | flags::KEEPS_CODE));
        h.u8(u8::from(self.run.checked()));
        h.u8(u8::from(self.run.report()));
        h.finish()
    }

    /// What a later build of the same program has too, whatever it changed: the
    /// store keeps what a link made of each unit once for each program.
    fn program(&self) -> Hash128 {
        let mut h = hd_base::StableHasher::new("link-program-v1");
        h.str(&self.run.package);
        h.str(&format!("{:?}", self.run.goal));
        h.u32(u32_of(self.chunk));
        h.finish()
    }

    /// Writes what the keys of the units are made from: each body, by its hash
    /// and the paths it names; those paths; and the fingerprint of each
    /// declaration of the program.
    fn write_bodies(&self, w: &mut Writer) {
        let stores = self.on(flags::STORES);
        let hashes = if stores {
            hd_sched::par_map(&self.bodies, |&(body, id)| self.body_hash(body, id))
        } else {
            self.bodies.iter().map(|_| None).collect()
        };
        let names = self.run.names();
        let mut paths: Vec<Hash128> = Vec::new();
        let mut at = HashMap::default();
        w.len_of(&self.bodies);
        for ((body, _), hash) in self.bodies.iter().zip(hashes) {
            w.u32(u32_of(body.len()));
            w.u8(u8::from(body.kind == BodyKind::Fn));
            if !stores {
                continue;
            }
            w.u8(u8::from(hash.is_some()));
            let Some((hash, defs)) = hash else {
                continue;
            };
            w.hash(hash);
            w.len_of(&defs);
            for def in defs {
                w.u32(*at.entry(def).or_insert_with(|| {
                    paths.push(names.path_hash(def));
                    u32_of(paths.len() - 1)
                }));
            }
        }
        w.len_of(&paths);
        for path in paths {
            w.hash(path);
        }
        let decls = stores.then(|| self.run.decls(self.p));
        w.u32(decls.map_or(0, |decls| u32_of(decls.deep().len())));
        for (&path, &deep) in decls.into_iter().flat_map(Decls::deep) {
            w.hash(path);
            w.hash(deep);
        }
    }

    /// The hash of everything `body` holds but its node indices
    /// (`hd_tir::body::tir_hash`), and every declaration it names, with its
    /// ancestors; `id` is an instance that runs it. An owned form's comes with
    /// the bytes the store holds or was given (`own::Named`); a body the link
    /// changed or generated is encoded.
    fn body_hash(&self, body: &Body, id: InstId) -> Option<(Hash128, Vec<DefId>)> {
        let r = self.run;
        let encoded = |args| {
            let (bytes, paths) = body.stored(r.tables(), r.pool.list_items(args)).ok()?;
            let defs = paths.iter().map(|p| DefId::from_raw(p.raw())).collect();
            Some((hd_tir::body::tir_hash(&bytes), defs))
        };
        let at = std::ptr::from_ref(body).addr();
        let wired = (self.p.wires.read(at as u64))
            .get(&at)
            .map(|w| ((w.named.0, w.named.1.to_vec()), w.named.2));
        let Some((wired, args)) = wired else {
            return encoded(r.fingerprint_args(self.c.collected.table.args[id.idx()]));
        };
        debug_assert!(
            encoded(args).as_ref() == Some(&wired),
            "an owned form's stored hash is not its encoding's"
        );
        Some(wired)
    }

    /// What the body of instance `row` says to its callers; `None` for one
    /// with no body of its own, whose signature says it.
    fn callee(&self, row: u32) -> Option<CalleeBody> {
        let id = InstId::from_raw(row);
        let c = &self.c.collected;
        c.table.item.get(id.idx())?;
        let body = self.run.collected_body(self.p, c, id)?;
        Some(CalleeBody {
            function: body.kind == BodyKind::Fn,
            params: body.params().map(|(_, ty)| ty).collect(),
            taken: body.taken(),
        })
    }

    /// The request to the emitter whose bodies are `bodies`, by number, and
    /// whose part after them is `rest` (`pkg.emit.request`).
    ///
    /// # Errors
    /// A body with a type that no message can hold.
    fn request(&self, bodies: &[u8], rest: &[u8]) -> StageResult<Vec<u8>> {
        let run = self.run;
        let settings = self.env.opt_settings(false);
        let mut tables = TableWriter::new(&run.pool, &run.paths, &run.syms);
        let shims = [run.known.retain_value, run.known.release_value].map(|d| tables.def(d));
        let bodies = bodies.as_chunks::<4>().0;
        let mut held = Writer::default();
        held.len_of(bodies);
        for number in bodies {
            let at = u32::from_le_bytes(*number) as usize;
            let (body, _) = self.bodies.get(at).ok_or_else(another_form)?;
            let from = held.bytes.len();
            held.u32(0);
            body.put(&mut tables, &mut held)?;
            let size = u32_of(held.bytes.len() - from - 4);
            held.bytes[from..from + 4].copy_from_slice(&size.to_le_bytes());
        }
        hd_wasm::work::link_bodies(bodies.len());
        let mut w = Writer::default();
        w.u32(REQUEST_VERSION);
        w.blob(&settings);
        tables.write(&mut w);
        for row in shims {
            w.u32(row);
        }
        w.bytes.extend(held.bytes);
        w.bytes.extend_from_slice(rest);
        w.blob(&self.c.collected.file);
        Ok(w.bytes)
    }

    /// The entries of the units keyed `keys` ([`GET`]), but one whose reads of
    /// other bodies have another answer now.
    fn entries(&self, keys: &[u8]) -> Vec<u8> {
        let entries = hd_sched::par_map(keys.as_chunks::<16>().0, |key| {
            let key = Hash128(u128::from_le_bytes(*key));
            let sections = self.run.lookup(EntryKind::Unit, key)?;
            let [_, _, _, reads] = &sections[..] else {
                return None;
            };
            self.env.unchanged_reads(reads).then_some(sections)
        });
        let mut w = Writer::default();
        for entry in entries {
            w.u8(u8::from(entry.is_some()));
            for section in entry.iter().flat_map(|sections| &sections[..3]) {
                w.blob(section);
            }
        }
        w.bytes
    }

    /// What the store has under each of `keys` of what an earlier link made of
    /// a unit ([`MADE`]). The stage checks what it was made from.
    fn made(&self, keys: &[u8]) -> Vec<u8> {
        let entries = hd_sched::par_map(keys.as_chunks::<16>().0, |key| {
            let key = Hash128(u128::from_le_bytes(*key));
            self.run.lookup(EntryKind::Linked, key)
        });
        let mut w = Writer::default();
        for entry in &entries {
            let held = entry.as_ref().and_then(|sections| sections.first());
            w.blob(held.map_or(&[], |held| held));
        }
        w.bytes
    }

    /// Stores the entries that `question` lists ([`KEEP_MADE`]); `None` when it
    /// does not read.
    fn keep_made(&self, question: &[u8]) -> Option<()> {
        let mut r = Reader::new(question);
        let mut entries = Vec::new();
        while r.ok() && !r.at_end() {
            entries.push((r.hash(), r.blob()));
        }
        if !r.ok() {
            return None;
        }
        hd_sched::par_map(&entries, |(key, entry)| {
            self.run.put(EntryKind::Linked, *key, &[entry]);
        });
        Some(())
    }

    /// Stores the units that `question` lists ([`PUT`]), whose bytes are among
    /// `kept`; `None` when it does not read.
    fn store(&self, question: &[u8], kept: &[u8]) -> Option<()> {
        let mut r = Reader::new(question);
        let units: Vec<_> = (0..r.count())
            .map(|_| {
                let (key, insts, types) = (r.hash(), r.blob(), r.blob());
                let (from, len) = (r.u32() as usize, r.u32() as usize);
                let rows: Vec<u32> = (0..r.count()).map(|_| r.u32()).collect();
                let unit = kept.get(from..from.checked_add(len)?)?;
                Some((key, [insts, types, unit], rows, r.blob()))
            })
            .collect::<Option<_>>()?;
        if !r.ok() || !r.at_end() {
            return None;
        }
        hd_sched::par_map(&units, |(key, [insts, types, unit], rows, stated)| {
            let mut reads = self.env.p.copies.reads(stated);
            for &row in rows {
                self.read_body(row, &mut reads);
            }
            // One that was answered two ways is not stored.
            if let Some(reads) = self.run.kept_reads(&reads) {
                (self.run).put(EntryKind::Unit, *key, &[insts, types, unit, &reads]);
            }
        });
        Some(())
    }

    /// Adds the body of instance `row` to `reads`, when it is its item's. An
    /// instance's own says in its key what it was made from.
    fn read_body(&self, row: u32, reads: &mut own::reads::Reads) {
        let id = InstId::from_raw(row);
        let c = &self.c.collected;
        if matches!(c.table.sub.get(id.idx()), Some(Sub::Body(_)))
            && !c.instance_bodies.contains_key(&id)
        {
            self.env.read_body(c.table.item[id.idx()], reads);
        }
    }

    /// The module of the job's `answer`, or why there is none.
    fn read(&self, mut answer: Vec<u8>) -> StageResult<Linked> {
        let mut r = Reader::new(&answer);
        if r.u8() == 0 {
            let (why, row, words) = (r.u8(), r.u32(), r.str());
            return Err(self.refused(why, row, words));
        }
        let (steps, reused) = (r.u64(), r.count());
        let emitted: Vec<u32> = (0..r.count()).map(|_| r.u32()).collect();
        let shims = r.count();
        let worked = r.u32() as usize;
        let functions = hd_wasm::read_origins(&mut r).ok_or_else(another_form)?;
        let form = r.blob().to_vec();
        if !r.ok() {
            return Err(another_form());
        }
        let at = r.pos();
        self.count(steps, reused, &emitted, shims);
        hd_base::work::add(hd_base::work::Counter::LinkedFunctions, worked as u64);
        lock(&self.run.counters).linked_functions += worked;
        Ok(Linked {
            wasm: answer.split_off(at),
            functions,
            form,
        })
    }

    /// Says what the link did: `HD_WORK`, the trace and the run's counters.
    fn count(&self, steps: u64, reused: usize, emitted: &[u32], shims: usize) {
        use hd_base::work::{Counter, add};
        hd_wasm::work::emission(steps);
        hd_wasm::work::shims_emitted(shims);
        add(Counter::UnitsReused, reused as u64);
        add(Counter::UnitsEmitted, emitted.len() as u64);
        add(Counter::StageUnits, (emitted.len() + shims) as u64);
        if !self.on(flags::STORES) {
            return;
        }
        drop(hd_base::trace::span("phase", || {
            format!("link: units emitted {}, reused {reused}", emitted.len())
        }));
        let names = self.run.names();
        let items = &self.c.collected.table.item;
        // A split test program's chunks each report theirs.
        let mut c = lock(&self.run.counters);
        (c.units_emitted).extend(emitted.iter().map(|&row| names.path(items[row as usize])));
        c.units_reused += reused;
        c.decl_rows = c.decl_rows.max(self.p.decls.get().map_or(0, |d| d.rows));
    }

    /// The error that the job says in `words`, for the reason `why`: a limit of
    /// the language, at the code that asked for instance `row`, or a bug.
    fn refused(&self, why: u8, row: u32, words: &str) -> NotImplemented {
        let words = words.to_owned();
        let error = match why {
            EMITTER => NotImplemented::bug(Stage::Emit, words),
            LINKER => failed(&words),
            VALUE_SIZE => NotImplemented::limit(Stage::Emit, Limit::ValueSize, words),
            LANE_COUNT => NotImplemented::limit(Stage::Emit, Limit::LaneCount, words),
            VECTOR => NotImplemented::new(Stage::Emit, words),
            _ => return another_form(),
        };
        let table = &self.c.collected.table;
        // An error of the whole link has no row.
        let at = row as usize;
        let Some(&item) = table.item.get(at) else {
            return error;
        };
        hd_wasm::locate_instance_layout_error(
            error,
            || self.env.source_span(table.origin[at]),
            || self.env.source_span(SourceAt::decl(item)),
        )
    }
}

fn failed(why: &str) -> NotImplemented {
    NotImplemented::bug(Stage::Link, format!("the `code` stage failed: {why}"))
}

fn another_form() -> NotImplemented {
    failed("a message of another form")
}

/// What an instance of the stage was told by its questions about types and the
/// link, which name them by place from then on.
struct Talk<'l> {
    env: &'l Env<'l>,
    told: Told,
    of: OfLink<'l>,
}

/// What a callee's body says, by its row ([`Link::callee`]).
type Callee<'l> = &'l dyn Fn(u32) -> Option<CalleeBody>;

impl<'l> Talk<'l> {
    fn new(link: &'l Link<'_, '_>, callee: Callee<'l>, told: Told) -> Self {
        let of = OfLink {
            callee: Some(callee),
            c: link.c_tables,
            given: RefCell::default(),
        };
        Talk {
            env: link.env,
            told,
            of,
        }
    }

    fn answer(&mut self, question: &[u8]) -> Vec<u8> {
        Question::read(question)
            .map_or_default(|asked| self.env.link_answer(asked, &mut self.told, &self.of))
    }
}

/// The questions of one link's job, answered (`pkg.link.host`).
struct Serves<'l, 'r, 'a> {
    link: &'l Link<'r, 'a>,
    runner: &'l dyn StageRunner,
    asks: Talk<'l>,
    /// Of the emitter that runs in the job's own instance.
    inner: Option<(Talk<'l>, Recording)>,
    callee: Callee<'l>,
    /// All the units' bytes: the answers to [`GET`], [`EMIT`] and [`MADE`] and what
    /// [`KEEP`] gave, in order. None where nothing is cut from them.
    kept: Option<Vec<u8>>,
    crew: Crew<'l>,
    failed: Option<NotImplemented>,
}

impl Serves<'_, '_, '_> {
    fn answer(&mut self, question: &[u8]) -> Vec<u8> {
        let Some((&kind, words)) = question.split_last() else {
            return Vec::new();
        };
        let made = match kind {
            PARTS => {
                let kept = self.kept.as_deref().unwrap_or_default();
                self.crew.run(words, kept).map_err(|why| failed(&why))
            }
            GET => {
                let _span = hd_base::trace::span("phase", || "link: stored units".to_owned());
                let entries = self.link.entries(words);
                self.keep(&entries);
                Ok(entries)
            }
            PUT => {
                let _span = hd_base::trace::span("phase", || "link: store units".to_owned());
                let kept = self.kept.as_deref().unwrap_or_default();
                let stored = self.link.store(words, kept);
                stored.map(|()| Vec::new()).ok_or_else(another_form)
            }
            MADE => {
                let _span = hd_base::trace::span("phase", || "link: earlier passes".to_owned());
                let entries = self.link.made(words);
                self.keep(&entries);
                Ok(entries)
            }
            KEEP_MADE => {
                let _span = hd_base::trace::span("phase", || "link: store passes".to_owned());
                let stored = self.link.keep_made(words);
                stored.map(|()| Vec::new()).ok_or_else(another_form)
            }
            EMIT => self.emit(words),
            REQUEST => self.request(words),
            KEEP => {
                if let Some((_, recording)) = self.inner.take() {
                    recording.done();
                }
                self.keep(words);
                Ok(Vec::new())
            }
            INNER => {
                let Some((talk, recording)) = &mut self.inner else {
                    return Vec::new();
                };
                let given = talk.answer(words);
                recording.answered(&given);
                return given;
            }
            ASKED => return self.asks.answer(words),
            _ => return Vec::new(),
        };
        made.unwrap_or_else(|why| {
            self.failed.get_or_insert(why);
            Vec::new()
        })
    }

    fn keep(&mut self, units: &[u8]) {
        if let Some(kept) = &mut self.kept {
            kept.extend_from_slice(units);
        }
    }

    /// The answers of as many instances of the stage to the requests that
    /// `words` list, at once.
    fn emit(&mut self, words: &[u8]) -> StageResult<Vec<u8>> {
        let mut r = Reader::new(words);
        let mut asked = Vec::new();
        while r.ok() && !r.at_end() {
            asked.push((r.blob(), r.blob()));
        }
        if !r.ok() {
            return Err(another_form());
        }
        let (link, runner) = (self.link, self.runner);
        let answers = hd_sched::par_map(&asked, |&(bodies, rest)| {
            let _span = hd_base::trace::span("phase", || {
                format!("link: emit units of {} bodies", bodies.len() / 4)
            });
            let request = link.request(bodies, rest)?;
            let callee = |row| link.callee(row);
            let mut talk = Talk::new(link, &callee, Told::default());
            let mut recording = Recording::start(&request);
            let mut stage = runner.code().map_err(|why| failed(&why))?;
            let units = selfhost::answer(&mut *stage, Asked::Units, request, &mut |question| {
                let given = talk.answer(question);
                recording.answered(&given);
                given
            });
            recording.done();
            units.map_err(|why| failed(&why))
        });
        let mut w = Writer::default();
        for units in answers {
            w.blob(&units?);
        }
        self.keep(&w.bytes);
        Ok(w.bytes)
    }

    /// The one request in `words`, which the job's own instance answers.
    fn request(&mut self, words: &[u8]) -> StageResult<Vec<u8>> {
        let mut r = Reader::new(words);
        let (bodies, rest) = (r.blob(), r.blob());
        if !r.ok() || !r.at_end() {
            return Err(another_form());
        }
        let request = self.link.request(bodies, rest)?;
        let talk = Talk::new(self.link, self.callee, Told::default());
        self.inner = Some((talk, Recording::start(&request)));
        Ok(request)
    }
}
