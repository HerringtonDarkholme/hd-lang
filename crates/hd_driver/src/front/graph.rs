//! What the loop of a run's front half has the driver do beside the jobs
//! (`selfhost/src/graph/job.hd`): take the rows that still hold and those that a
//! job made, report what they say, and write the records. The loop decides what
//! the run reads and builds, in which order, under which keys, and which stored
//! rows still hold.

use super::{
    CacheSection, EntryKind, Found, Hash128, Mutex, OnceLock, Reader, Run, Stage, decode_runs,
    lock, rows, selfhost, u32_of,
};

/// Where a row that the run takes is (`From` of `selfhost/src/graph/run.hd`).
enum From {
    Stored(std::ops::Range<usize>),
    Built,
}

/// What the loop said of the run so far.
#[derive(Default)]
pub(crate) struct Loop {
    /// Per module, whether the run builds it.
    pub(crate) modules: OnceLock<Vec<bool>>,
    /// The build ID every remote frame carries (`module.remote.handle-call.build`).
    pub(crate) build_id: OnceLock<u64>,
    /// What the linked program is known by, when there is one to link.
    pub(crate) program: OnceLock<Hash128>,
    /// The units that no job is left of, in the order that the loop said so.
    pub(crate) settled: Mutex<Vec<u32>>,
    /// Whether the run reads the builds of its units after the loop
    /// ([`Run::doc_scopes`]), so that no unit is said to be settled.
    pub(crate) keeps: bool,
    /// The instance that the run opened in (`crate::modules`), which the loop
    /// has, when it is none of the workers'.
    pub(crate) own: Option<selfhost::Session>,
}

impl Run<'_> {
    /// The modules that module `m` depends on, itself left out: the module
    /// graph's dependency edges, which order initialization
    /// (`module.init.use-graph`).
    pub(crate) fn use_edges(&self, m: usize) -> Vec<usize> {
        self.deps[m].iter().map(|d| d.idx()).collect()
    }

    /// Does what the loop says, in its order: what a job reads is there before
    /// the job starts. `None` when the list does not read.
    pub(super) fn follow(&self, mut r: Reader<'_>) -> Option<()> {
        for _ in 0..r.count() {
            // The run ends with that error alone, and stores nothing more.
            if self.stop_source_error() {
                return Some(());
            }
            let what = r.u8();
            if what == 0 {
                let modules = r.blob().iter().map(|on| *on != 0).collect();
                let _ = self.looping.modules.set(modules);
                for (clean, on) in self.clean.iter().zip(r.blob()) {
                    if *on != 0 {
                        let _ = clean.set(true);
                    }
                }
                let _ = self.looping.build_id.set(r.u64());
                continue;
            }
            if what == 12 {
                let key = r.hash();
                r.ok().then_some(())?;
                self.put(EntryKind::Graph, key, &[]);
                continue;
            }
            if what == 17 {
                let _ = self.looping.program.set(r.hash());
                continue;
            }
            let at = r.u32() as usize;
            match what {
                3 => {
                    let from = from(&mut r);
                    let deep = r.hash();
                    let loose = r.u8() != 0;
                    r.ok().then_some(())?;
                    self.take_iface(at, &from, deep, loose);
                }
                4 => {
                    let named = r.str();
                    if !named.is_empty() {
                        // ruled out: every name of an interface comes through a
                        // `use`, an edge of the graph, or from a language unit.
                        // Only one of those that names a later unit gets here.
                        let what = format!(
                            "its interface names an item of unit {named}, which it does not use"
                        );
                        let bug = selfhost::resolve_bug(&self.table.units[at].path, &what);
                        self.stage::<()>(Stage::UnitIface, Err(bug));
                    }
                    let _ = self.iface[at].set(None);
                }
                6 => {
                    let from = from(&mut r);
                    r.ok().then_some(())?;
                    self.take_header(at, &from);
                }
                10 => {
                    let _ = self.check[at].set(None);
                }
                11 => {
                    let index = r.blob();
                    let changed = r.u8() != 0;
                    self.rows.write(at, index, changed, &mut r);
                }
                15 => {
                    let _ = self.init_runs[at].set(decode_runs(r.blob())?);
                }
                16 if self.looping.keeps => {}
                16 => {
                    for m in &self.table.units[at].modules {
                        self.files.settle(m.idx());
                    }
                    lock(&self.looping.settled).push(u32_of(at));
                }
                _ => return None,
            }
        }
        (r.ok() && r.at_end()).then_some(())
    }

    /// The sections of the row `from` of unit `u`, which this run holds from
    /// here on.
    fn sections_from(&self, kind: rows::Kind, u: usize, from: &From) -> Option<Vec<CacheSection>> {
        match from {
            From::Stored(at) => {
                let set = usize::from(self.table.units[u].package) * 2 + 1;
                self.rows.stored(set, at)
            }
            From::Built => rows::sections(self.rows.made(kind, u)?),
        }
    }

    /// Takes the interface of unit `u`, and what it reports.
    fn take_iface(&self, u: usize, from: &From, deep: Hash128, loose: bool) {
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
            From::Built => lock(&self.built[u]).take(),
            From::Stored(_) => None,
        };
        let held = HeldIface {
            sections,
            broken: broken.unwrap_or_else(|| NO_ROWS.to_vec()),
            deep,
            loose,
        };
        let m = unit.modules[0].idx();
        self.keep_input(m, |e| &mut e.iface, || held.clone());
        self.found(Found::Unit, u, &held.sections[1], true);
        {
            let mut c = lock(&self.counters);
            if matches!(from, From::Built) {
                c.ifaces_built.push(unit.path.clone());
            }
            c.deep_hashes.insert(unit.path.clone(), deep);
        }
        if held.loose {
            lock(&self.loose).push(u32_of(u));
        }
        let _ = self.iface[u].set(Some(held));
    }

    /// Reports what the uses of unit `u` were found to.
    fn take_header(&self, u: usize, from: &From) {
        let sections = self.sections_from(rows::Kind::Header, u, from);
        if matches!(from, From::Built) {
            self.computed(Stage::HeaderCheck);
        }
        if let Some([uses]) = sections.as_deref() {
            self.found(Found::Unit, u, uses, true);
            let m = self.table.units[u].modules[0].idx();
            self.keep_input(m, |e| &mut e.header, || uses.to_vec());
        } else {
            let path = &self.table.units[u].path;
            let e = selfhost::resolve_bug(path, "its use diagnostics do not read");
            self.stage::<()>(Stage::HeaderCheck, Err(e));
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
/// gets the bytes as they are.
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
}

fn range(r: &mut Reader<'_>) -> std::ops::Range<usize> {
    let (at, len) = (r.u32() as usize, r.u32() as usize);
    at..at + len
}

fn from(r: &mut Reader<'_>) -> From {
    match r.u8() {
        0 => From::Stored(range(r)),
        _ => From::Built,
    }
}

impl crate::Env<'_> {
    pub(crate) fn build_id(&self) -> u64 {
        self.run.looping.build_id.get().copied().unwrap_or(0)
    }
}
