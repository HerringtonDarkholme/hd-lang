//! The driver's side of the loop of a run's front half, which the front stage
//! is (`selfhost/src/graph/run.hd`, over the bytes of
//! `selfhost/src/graph/job.hd`): the driver gives it the module graph, says
//! which jobs ended, and does what it answers. The loop decides what the run
//! reads and builds, in which order, under which keys, and which stored rows
//! still hold.
//!
//! The thread whose job ended tells the loop, unless another does that now,
//! which then tells it this too: the loop runs one step at a time, and no
//! thread waits for it. A run of several threads gives it an instance of its
//! own, so that a long job never holds it up.

use super::{
    Arc, CacheSection, ENGINE_MODULE, EntryKind, Goal, Hash128, ModuleId, Mutex, NotImplemented,
    OnceLock, Reader, ReusedIface, Role, Run, SkimOut, Spawn, Stage, TaskId, TaskKind, UnitIface,
    Writer, decode_iface_diags, language_modules, lock, rows, rt_roots, selfhost, u32_of,
};

/// A job that ended (`Ended` of `selfhost/src/graph/run.hd`).
pub(crate) enum Ended {
    Parsed(usize, bool),
    /// What the build of the unit read and its digest, and how many bytes its
    /// row and that of what its uses report have.
    Built(usize, Vec<u8>, usize, usize),
    Stopped(usize),
    /// With the length of the row that the run holds now, if any, as after.
    Used(usize, Option<usize>),
    Pathed(usize),
    Checked(usize, Option<usize>),
}

/// Where a row that the run takes is (`From` of `selfhost/src/graph/run.hd`).
enum From {
    Stored(std::ops::Range<usize>),
    Built,
    Kept(usize),
}

/// What the run is about: per unit, whether it builds or reads its interface;
/// per module, whether it is about it and whether it checks its bodies; and
/// the files that a row says parse.
#[derive(Default)]
pub(crate) struct About {
    pub(crate) units: Vec<bool>,
    pub(crate) modules: Vec<bool>,
    pub(crate) checked: Vec<bool>,
    pub(crate) parsed: Vec<bool>,
}

/// The state of the loop on this side.
pub(crate) struct Loop {
    /// Its own instance, unless the run has one thread, whose instance has it.
    own: Option<selfhost::Session>,
    steps: Mutex<Steps>,
    pub(crate) about: OnceLock<About>,
    /// Per module, the key of its check, and the place of its row under it.
    pub(crate) checks: Vec<OnceLock<(Hash128, Option<std::ops::Range<usize>>)>>,
    /// Per unit whose uses a job looks at, the keys of its source and of that.
    pub(crate) uses: Vec<OnceLock<(Hash128, Hash128)>>,
}

#[derive(Default)]
struct Steps {
    /// What the loop was not told of yet.
    ended: Vec<Ended>,
    /// A thread runs the loop, or it stopped for good.
    busy: bool,
    /// The tasks that parsed a module and built a unit, which those that read
    /// what they made run near.
    parses: Vec<Option<TaskId>>,
    builds: Vec<Option<TaskId>>,
}

impl Loop {
    pub(crate) fn new(threads: usize, modules: usize, units: usize) -> Self {
        Self {
            own: (threads > 1).then(|| selfhost::Session::holding(1)),
            steps: Mutex::new(Steps {
                parses: vec![None; modules],
                builds: vec![None; units],
                ..Steps::default()
            }),
            about: OnceLock::new(),
            checks: (0..modules).map(|_| OnceLock::new()).collect(),
            uses: (0..units).map(|_| OnceLock::new()).collect(),
        }
    }
}

/// The flags of a run (`selfhost/src/graph/given.hd`).
mod run_is {
    pub(super) const ANALYZE: u32 = 1;
    pub(super) const INTERFACES: u32 = 2;
    pub(super) const VERIFY: u32 = 4;
    pub(super) const FIXTURE: u32 = 8;
    pub(super) const TESTS: u32 = 16;
    pub(super) const PROGRAM: u32 = 32;
    pub(super) const NARROWED: u32 = 64;
    pub(super) const SUPPLIED_STD: u32 = 128;
    pub(super) const LEAVES: u32 = 256;
}

/// Those of a module.
mod module_is {
    pub(super) const ENTRY: u32 = 1;
    pub(super) const ENTERED: u32 = 2;
    pub(super) const HAS_TESTS: u32 = 4;
    pub(super) const DERIVES: u32 = 8;
    pub(super) const BROKEN_USE: u32 = 16;
    pub(super) const READ: u32 = 32;
    pub(super) const ROOT: u32 = 64;
    pub(super) const USABLE: u32 = 128;
    pub(super) const TEST: u32 = 256;
    pub(super) const PUBLISHED: u32 = 512;
}

/// No module (`NONE` of `selfhost/src/graph/given.hd`).
const NONE: u32 = u32::MAX;

fn flags(of: &[(u32, bool)]) -> u32 {
    of.iter().filter(|(_, on)| *on).map(|(flag, _)| flag).sum()
}

fn perhaps(w: &mut Writer, hash: Option<Hash128>) {
    w.u8(u8::from(hash.is_some()));
    if let Some(hash) = hash {
        w.hash(hash);
    }
}

fn places(w: &mut Writer, at: impl IntoIterator<Item = usize>) {
    let at: Vec<usize> = at.into_iter().collect();
    w.len_of(&at);
    for k in at {
        w.u32(u32_of(k));
    }
}

impl Run<'_> {
    /// `UnitGraph`: reads the earlier inputs of a REPL session, which get no
    /// task, so that a build does not grow with the session, and starts the
    /// loop.
    #[inline(never)]
    pub(crate) fn unit_graph(&self, sp: &dyn Spawn) {
        {
            // module_graph already skimmed all modules in parallel. Count
            // those successes once, without a task per file.
            let mut report = self.report_lock();
            report.stages.entry(Stage::Skim).or_default().ok += self.skim.len();
            report.ok(Stage::UnitGraph);
        }
        self.kept.get_or_init(|| {
            (0..self.table.units.len())
                .map(|fi| self.read_kept(fi))
                .collect()
        });
        lock(&self.looping.steps).busy = true;
        self.go_on(sp, Some(self.start()));
    }

    /// Tells the loop what ended, and does what comes next.
    pub(crate) fn ended(&self, sp: &dyn Spawn, ended: Ended) {
        let mut steps = lock(&self.looping.steps);
        steps.ended.push(ended);
        if !std::mem::replace(&mut steps.busy, true) {
            drop(steps);
            self.go_on(sp, None);
        }
    }

    /// Runs the loop until nothing more ended, `start` first.
    fn go_on(&self, sp: &dyn Spawn, mut start: Option<Vec<u8>>) {
        loop {
            let job = start.take().unwrap_or_else(|| {
                let mut steps = lock(&self.looping.steps);
                let ended = std::mem::take(&mut steps.ended);
                steps.busy = !ended.is_empty();
                told(&ended)
            });
            if job.is_empty() {
                return;
            }
            let _span = hd_base::trace::span("phase", || "graph".to_owned());
            let stages = self.looping.own.as_ref().unwrap_or(&self.files.stages);
            let todo = stages
                .hold(None, None)
                .and_then(|mut front| front.graph(job, &mut |asked| self.loop_answer(asked)));
            let done = todo.and_then(|todo| {
                let what = "the loop's list of what to do does not read";
                (self.follow(sp, &todo))
                    .ok_or_else(|| NotImplemented::bug(Stage::UnitGraph, what.to_owned()))
            });
            if let Err(e) = done {
                // Still busy: a loop that failed is told nothing more.
                self.stage::<()>(Stage::UnitGraph, Err(e));
                sp.add(TaskKind::PackageResult, &[]);
                return;
            }
        }
    }

    /// The answer to what the loop asks (`selfhost/src/graph/job.hd`).
    fn loop_answer(&self, asked: &[u8]) -> Vec<u8> {
        let asked = String::from_utf8_lossy(asked);
        let words: Vec<&str> = asked.split(' ').collect();
        match words[..] {
            ["claim", package, key] => {
                let has = (package.parse().ok())
                    .zip(u128::from_str_radix(key, 16).ok())
                    .is_some_and(|(p, key)| self.rows.claim(p, Hash128(key)));
                self.count_lookup(EntryKind::Graph, !has);
                vec![b'0' + u8::from(has)]
            }
            ["record", set] => set.parse().map_or_default(|set| self.rows.index(set)),
            ["text", m] => (m.parse().ok())
                .and_then(|m: usize| (m < self.texts.len()).then(|| self.texts[m].as_bytes()))
                .map_or_default(<[u8]>::to_vec),
            _ => Vec::new(),
        }
    }

    /// The job that starts the loop: `Given` of `selfhost/src/graph/given.hd`.
    /// Cost: linear in the modules and the edges.
    fn start(&self) -> Vec<u8> {
        let mut w = Writer::default();
        w.bytes.extend_from_slice(b"graph start\n");
        let entry = match &self.goal {
            Goal::Program { entry } | Goal::Scenario { entry, .. } => {
                let root = hd_project::package_ident(&self.package);
                self.table.module(&format!("{root}.{entry}"))
            }
            Goal::Engine => self.table.module(ENGINE_MODULE),
            _ => None,
        };
        let analyze = self.analyze();
        let roots = self.check_roots.as_ref().filter(|_| analyze);
        w.u32(flags(&[
            (run_is::ANALYZE, analyze),
            (run_is::INTERFACES, self.metadata_only),
            (run_is::VERIFY, self.verify_tir),
            (run_is::FIXTURE, matches!(self.goal, Goal::Fixture { .. })),
            (
                run_is::TESTS,
                matches!(self.goal, Goal::Tests { .. } | Goal::CheckTests),
            ),
            (run_is::PROGRAM, entry.is_some()),
            (run_is::NARROWED, roots.is_some()),
            (run_is::SUPPLIED_STD, self.package != "std"),
            (run_is::LEAVES, self.reusing.is_some()),
        ]));
        for key in [self.toolchain, self.check_package, self.root_settings] {
            w.hash(key);
        }
        w.u8(u8::from(self.body_fuel.is_some()));
        if let Some(steps) = self.body_fuel {
            w.u64(steps);
        }
        perhaps(&mut w, self.host_reads.entry);
        self.give_packages(&mut w);
        w.len_of(&self.table.modules);
        for m in 0..self.table.modules.len() {
            self.give_module(&mut w, m, roots);
        }
        w.len_of(&self.table.units);
        for unit in &self.table.units {
            let u = unit.id.idx();
            w.str(&unit.path);
            w.u32(unit.package.into());
            places(&mut w, unit.modules.iter().map(|m| m.idx()));
            places(&mut w, self.graph.uses[u].iter().map(|v| v.idx()));
            let namespace = self.graph.namespaces.get(u).copied().unwrap_or(false);
            w.u8(u8::from(namespace));
        }
        places(&mut w, self.graph.order.iter().map(|u| u.idx()));
        places(&mut w, language_modules(&self.table));
        let runtime = rt_roots(&self.table, self.checked(), self.report());
        places(&mut w, runtime.map(ModuleId::idx));
        let repl = self.repl_inputs();
        for m in [entry.map(ModuleId::idx), repl.input, repl.lib] {
            w.u32(m.map_or(NONE, u32_of));
        }
        w.len_of(&repl.sorted);
        for &(number, m) in &repl.sorted {
            w.u32(number);
            w.u32(u32_of(m));
            w.u8(u8::from(!repl.failed.contains(&number)));
            w.u8(u8::from(repl.with_lib[m]));
        }
        let kept: Vec<_> = (self.iface.iter().enumerate())
            .filter_map(|(u, held)| Some((u, held.get()?.as_ref()?)))
            .collect();
        w.len_of(&kept);
        for (u, held) in kept {
            w.u32(u32_of(u));
            w.hash(held.deep);
            w.blob(held.digest());
        }
        w.len_of(&self.left);
        for (own, left) in &self.left {
            w.hash(*own);
            w.hash(left.read);
            w.u32(u32_of(left.row.len()));
            perhaps(&mut w, left.header.as_ref().map(|(key, _)| *key));
            w.u32(u32_of(left.header.as_ref().map_or(0, |(_, row)| row.len())));
            w.blob(&left.note);
        }
        w.bytes
    }

    fn give_packages(&self, w: &mut Writer) {
        w.len_of(&self.table.packages);
        for (p, uses) in self.table.uses.iter().enumerate() {
            // Two packages of one name never share a row
            // (`module.dep.identity`).
            w.hash(if p == 0 {
                self.package_key
            } else {
                hd_cache::package_key(&self.table.identities[p])
            });
            w.u8(u8::from(self.fetched[p]));
            w.u8(u8::from(self.rows.partial(p)));
            w.hash(self.rows.unit_record(p));
            let requires = self.table.requires[p].iter();
            let all = requires.chain(&self.table.dev_requires[p]);
            places(w, all.map(|(_, q)| usize::from(*q)));
            let mut roots = hd_base::StableHasher::new("use-roots");
            roots.str(&self.table.roots[p]);
            roots.u32(u32_of(uses.deps.len()));
            for (name, root) in &uses.deps {
                roots.str(name);
                roots.str(root);
            }
            for (name, root, back) in &uses.dev {
                roots.str(name);
                roots.str(root);
                roots.u8(u8::from(*back));
            }
            w.hash(roots.finish());
        }
    }

    fn give_module(&self, w: &mut Writer, m: usize, roots: Option<&Vec<String>>) {
        let module = &self.table.modules[m];
        let SkimOut { file, names } = self.skim_of(m);
        w.str(&module.path);
        w.str(&self.table.sources[m].1);
        w.u32(module.package.into());
        w.u32(module.unit.raw());
        let read = self.reached.as_ref().is_none_or(|reached| reached[m]);
        let root = roots.is_some_and(|roots| roots.contains(&self.table.files[module.file.idx()]));
        w.u32(flags(&[
            (module_is::ENTRY, self.entry_module(m)),
            (module_is::ENTERED, self.runs_entry_behavior(m)),
            (module_is::HAS_TESTS, file.has_tests_block),
            (module_is::DERIVES, file.derives),
            (module_is::BROKEN_USE, names.broken),
            (module_is::READ, read),
            (module_is::ROOT, root),
            (module_is::USABLE, !module.entry),
            (module_is::TEST, module.role == Role::Test),
            (module_is::PUBLISHED, module.published),
        ]));
        w.u32(file.len);
        for hash in [
            file.source_hash,
            file.token_hash,
            file.api_text_hash,
            file.doc_hash,
            file.template_text_hash,
            names.publication,
        ] {
            w.hash(hash);
        }
        let mut own = hd_base::StableHasher::new("module-roots");
        own.str(&module.base);
        own.str(&module.floor);
        own.u8(module.access as u8);
        w.hash(own.finish());
        let id = ModuleId::from_raw(u32_of(m));
        perhaps(w, self.host_reads.boundaries.get(&id).copied());
        places(w, names.library.iter().map(|m| m.idx()));
        places(w, names.tests.iter().map(|m| m.idx()));
    }

    /// Does what the loop says, in its order: what a job reads is there before
    /// the job starts. `None` when the list does not read.
    fn follow(&self, sp: &dyn Spawn, todo: &[u8]) -> Option<()> {
        let mut r = Reader::new(todo);
        for _ in 0..r.count() {
            // The run ends with that error alone, and stores nothing more.
            if self.stop_source_error() {
                return Some(());
            }
            let what = r.u8();
            if what == 0 {
                let mut mask = || r.blob().iter().map(|on| *on != 0).collect();
                let _ = self.looping.about.set(About {
                    units: mask(),
                    modules: mask(),
                    checked: mask(),
                    parsed: mask(),
                });
                continue;
            }
            let at = r.u32() as usize;
            match what {
                1 => {
                    // cost: one task for each request of hd's loop.
                    let task = spawn(sp, TaskKind::Parse(u32_of(at)), r.u32(), None);
                    lock(&self.looping.steps).parses[at] = Some(task);
                }
                2 => {
                    let mut steps = lock(&self.looping.steps);
                    let modules = &self.table.units[at].modules;
                    let near = modules.iter().find_map(|m| steps.parses[m.idx()]);
                    // cost: one task for each request of hd's loop.
                    let task = spawn(sp, TaskKind::UnitIface(u32_of(at)), r.u32(), near);
                    steps.builds[at] = Some(task);
                }
                3 => {
                    let from = from(&mut r);
                    let (own, read, deep) = (r.hash(), r.hash(), r.hash());
                    let loose = r.u8() != 0;
                    let note = r.blob();
                    r.ok().then_some(())?;
                    self.take_iface(at, &from, (own, read), (deep, loose), note);
                }
                4 => {
                    self.blocked(Stage::UnitIface);
                    let _ = self.iface[at].set(None);
                }
                5 => {
                    let _ = self.looping.uses[at].set((r.hash(), r.hash()));
                    self.spawn_near(sp, TaskKind::HeaderCheck(u32_of(at)), r.u32(), at);
                }
                6 => {
                    let from = from(&mut r);
                    let keys = (r.hash(), r.hash());
                    r.ok().then_some(())?;
                    self.take_header(at, &from, keys);
                }
                7 => self.blocked(Stage::HeaderCheck),
                8 => {
                    // cost: one task for each request of hd's loop.
                    spawn(sp, TaskKind::HeaderCheck(u32_of(at)), r.u32(), None);
                }
                9 => {
                    let key = r.hash();
                    let row = (r.u8() != 0).then(|| range(&mut r));
                    let _ = self.looping.checks[at].set((key, row));
                    let unit = self.table.modules[at].unit.idx();
                    self.spawn_near(sp, TaskKind::ModulePrep(u32_of(at)), r.u32(), unit);
                }
                10 => {
                    for s in [Stage::ModulePrep, Stage::Body, Stage::ModuleFinish] {
                        self.blocked(s);
                    }
                    let _ = self.check[at].set(None);
                }
                11 => {
                    let index = r.blob();
                    let changed = r.u8() != 0;
                    self.rows.write(at, index, changed, &mut r);
                }
                12 => self.rows.release(at),
                _ => {
                    lock(&self.counters).key_steps = at;
                    sp.add(TaskKind::PackageResult, &[]);
                }
            }
        }
        (r.ok() && r.at_end()).then_some(())
    }

    /// [`spawn`] near the task that built the interface of unit `unit`, whose
    /// worker has what the job reads.
    fn spawn_near(&self, sp: &dyn Spawn, kind: TaskKind, rank: u32, unit: usize) {
        let near = lock(&self.looping.steps).builds[unit];
        // cost: one task for each request of hd's loop.
        spawn(sp, kind, rank, near);
    }

    /// The sections of the row `from` of unit `u`, which this run holds from
    /// here on.
    fn sections_from(&self, kind: rows::Kind, u: usize, from: &From) -> Option<Vec<CacheSection>> {
        match from {
            From::Stored(at) => {
                let set = usize::from(self.table.units[u].package) * 2 + 1;
                return self.rows.stored(set, at);
            }
            From::Built => {}
            From::Kept(k) => {
                let left = &self.left.get(*k)?.1;
                let row = match kind {
                    rows::Kind::Header => &left.header.as_ref()?.1,
                    _ => &left.row,
                };
                self.rows.make(kind, u, Arc::clone(row));
            }
        }
        rows::sections(self.rows.made(kind, u)?)
    }

    /// Takes the interface of unit `u`: what it reports now, and the rest when
    /// a reader asks ([`Self::iface_of`]).
    fn take_iface(
        &self,
        u: usize,
        from: &From,
        (own, read): (Hash128, Hash128),
        (deep, loose): (Hash128, bool),
        note: &[u8],
    ) {
        let unit = &self.table.units[u];
        let bug = |what: &str| selfhost::resolve_bug(&unit.path, what);
        let sections = self.sections_from(rows::Kind::Interface, u, from);
        let Some(sections) = sections.filter(|s| s.len() == SECTIONS) else {
            self.stage::<()>(
                Stage::UnitIface,
                Err(bug("its interface entry does not read")),
            );
            let _ = self.iface[u].set(None);
            return;
        };
        let broken = match from {
            From::Built => lock(&self.built[u]).as_ref().map(|b| b.broken.clone()),
            _ => None,
        };
        let made = match from {
            From::Kept(k) => Arc::clone(&self.left[*k].1.made),
            _ => Arc::default(),
        };
        if let Some(iface) = made.get().and_then(Option::as_ref) {
            let mut seen = lock(&self.reused_records);
            seen.0 += iface.items.decoded();
            seen.1 += iface.items.decoded_other();
        }
        let held = HeldIface {
            sections,
            broken: broken.unwrap_or_else(|| NO_ROWS.to_vec()),
            deep,
            loose,
            made,
        };
        if !note.is_empty() {
            self.leave_iface(u, own, read, note, &held);
        }
        let m = unit.modules[0].idx();
        self.keep_input(m, |e| &mut e.iface, || held.clone());
        if let Some(diags) = decode_iface_diags(&held.sections[1]) {
            self.emit_iface_diags(u, &diags);
        } else {
            let e = bug("its diagnostics do not read");
            self.stage::<()>(Stage::UnitIface, Err(e));
        }
        {
            let mut c = lock(&self.counters);
            if matches!(from, From::Built) {
                c.ifaces_built.push(unit.path.clone());
            }
            c.deep_hashes.insert(unit.path.clone(), deep);
        }
        self.report_lock().ok(Stage::UnitIface);
        let _ = self.iface[u].set(Some(held));
        let trace = lock(&self.built[u]).as_mut().and_then(|b| b.trace.take());
        if let Some((entry, asked)) = trace
            && let Err(e) = self.trace_unit(u, &entry, asked)
        {
            self.stage::<()>(Stage::UnitIface, Err(e));
        }
    }

    /// Leaves the interface `held` of unit `u` for the later builds of an
    /// empty [`Packages::reuse`] that this run fills, in bytes of its own.
    fn leave_iface(&self, u: usize, own: Hash128, read: Hash128, note: &[u8], held: &HeldIface) {
        // A member-local addition is only for the root whose role changes.
        let Some(left) = (self.reusing.as_ref())
            .filter(|_| self.reused.is_none() || self.table.units[u].package == 0)
        else {
            return;
        };
        let row = (self.rows.made(rows::Kind::Interface, u))
            .map_or_else(|| rows::row(&held.sections), Arc::clone);
        lock(left).insert(
            own,
            ReusedIface {
                read,
                note: note.to_vec(),
                row,
                made: Arc::clone(&held.made),
                header: None,
            },
        );
    }

    /// Reports what the uses of unit `u` were found to: `keys` are those of
    /// its source and of that.
    fn take_header(&self, u: usize, from: &From, keys: (Hash128, Hash128)) {
        let sections = self.sections_from(rows::Kind::Header, u, from);
        if matches!(from, From::Built) {
            self.computed(Stage::HeaderCheck);
        }
        match sections.as_deref() {
            Some([uses]) => {
                self.report_uses(u, uses, keys);
            }
            _ => self.no_uses(u),
        }
    }
}

/// How many sections the row of an interface has: its items, its diagnostics,
/// its anchors, its private names, its looping ones, the modules a REPL input
/// uses, its documentation, and its digest
/// (`selfhost/src/resolve/digest.hd`).
pub(crate) const SECTIONS: usize = 8;

/// The encoding of no names.
const NO_ROWS: [u8; 4] = [0; 4];

/// A unit's interface as its row holds it. A run that takes a row opens none
/// of it: the keys need its digest alone, which the loop has, and a stage
/// gets the bytes as they are. It decodes on the first use of an item.
#[derive(Clone, Debug)]
pub(crate) struct HeldIface {
    pub(crate) sections: Vec<CacheSection>,
    /// The names of the declarations that do not parse, which no row has.
    pub(crate) broken: Vec<u8>,
    /// The hash of what a reader reads of it, over the units it names.
    pub(crate) deep: Hash128,
    /// Whether it holds an implementation that neither its trait nor its type
    /// leads to.
    pub(crate) loose: bool,
    pub(crate) made: Arc<OnceLock<Option<Arc<UnitIface>>>>,
}

/// What a session compares: the same bytes read the same.
impl PartialEq for HeldIface {
    fn eq(&self, other: &Self) -> bool {
        (&self.sections, &self.broken, self.deep) == (&other.sections, &other.broken, other.deep)
    }
}

impl Eq for HeldIface {}

impl HeldIface {
    pub(crate) fn digest(&self) -> &[u8] {
        &self.sections[SECTIONS - 1]
    }

    /// The hash of every item, which coherence reads: the second of a digest.
    pub(crate) fn heads(&self) -> Hash128 {
        let mut r = Reader::new(self.digest());
        r.hash();
        r.hash()
    }

    /// The units that it names.
    pub(crate) fn mentions(&self) -> Vec<&str> {
        let mut r = Reader::new(self.digest());
        for _ in 0..4 {
            r.hash();
        }
        let _ = (r.u8(), r.u8());
        for _ in 0..r.count() {
            r.str();
        }
        (0..r.count()).map(|_| r.str()).collect()
    }
}

/// cost: one task; hd's loop asks for a file, a unit or a module once a run.
fn spawn(sp: &dyn Spawn, kind: TaskKind, rank: u32, near: Option<TaskId>) -> TaskId {
    let task = sp.add_held(kind, &[], rank);
    if let Some(near) = near {
        sp.near(task, near);
    }
    sp.release(task);
    task
}

fn range(r: &mut Reader<'_>) -> std::ops::Range<usize> {
    let (at, len) = (r.u32() as usize, r.u32() as usize);
    at..at + len
}

fn from(r: &mut Reader<'_>) -> From {
    match r.u8() {
        0 => From::Stored(range(r)),
        1 => From::Built,
        _ => From::Kept(r.u32() as usize),
    }
}

/// The job that tells what `ended`, empty for nothing.
fn told(ended: &[Ended]) -> Vec<u8> {
    let mut w = Writer::default();
    if ended.is_empty() {
        return w.bytes;
    }
    w.bytes.extend_from_slice(b"graph told\n");
    w.len_of(ended);
    let head = |w: &mut Writer, tag: u8, at: usize| {
        w.u8(tag);
        w.u32(u32_of(at));
    };
    let row = |w: &mut Writer, len: Option<usize>| {
        w.u8(u8::from(len.is_some()));
        if let Some(len) = len {
            w.u32(u32_of(len));
        }
    };
    for one in ended {
        match one {
            Ended::Parsed(m, clean) => {
                head(&mut w, 0, *m);
                w.u8(u8::from(*clean));
            }
            Ended::Built(u, found, len, uses) => {
                head(&mut w, 1, *u);
                w.blob(found);
                w.u32(u32_of(*len));
                w.u32(u32_of(*uses));
            }
            Ended::Stopped(u) => head(&mut w, 2, *u),
            Ended::Used(u, len) => {
                head(&mut w, 3, *u);
                row(&mut w, *len);
            }
            Ended::Pathed(u) => head(&mut w, 4, *u),
            Ended::Checked(m, len) => {
                head(&mut w, 5, *m);
                row(&mut w, *len);
            }
        }
    }
    w.bytes
}
