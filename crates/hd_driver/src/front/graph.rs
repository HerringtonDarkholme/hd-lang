//! What the loop of a run's front half has the driver do beside the jobs
//! (`selfhost/src/graph/job.hd`): take the rows that still hold and those that a
//! job made, report what they say, and write the records. The loop decides what
//! the run reads and builds, in which order, under which keys, and which stored
//! rows still hold.

use super::{
    Arc, CacheSection, EntryKind, Found, Hash128, Mutex, OnceLock, Reader, ReusedIface, Run, Stage,
    UnitIface, decode_runs, lock, rows, selfhost, u32_of,
};

/// Where a row that the run takes is (`From` of `selfhost/src/graph/run.hd`).
enum From {
    Stored(std::ops::Range<usize>),
    Built,
    Kept(usize),
}

/// What the loop said of the run so far.
#[derive(Default)]
pub(crate) struct Loop {
    /// Per module, whether the run builds it.
    pub(crate) modules: OnceLock<Vec<bool>>,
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
                continue;
            }
            if what == 12 {
                let key = r.hash();
                r.ok().then_some(())?;
                self.put(EntryKind::Graph, key, &[]);
                continue;
            }
            let at = r.u32() as usize;
            match what {
                3 => {
                    let from = from(&mut r);
                    let (own, read, deep) = (r.hash(), r.hash(), r.hash());
                    let loose = r.u8() != 0;
                    let note = r.blob();
                    r.ok().then_some(())?;
                    self.take_iface(at, &from, (own, read), (deep, loose), note);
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
                    let keys = (r.hash(), r.hash());
                    r.ok().then_some(())?;
                    self.take_header(at, &from, keys);
                }
                10 => {
                    let _ = self.check[at].set(None);
                }
                11 => {
                    let index = r.blob();
                    let changed = r.u8() != 0;
                    self.rows.write(at, index, changed, &mut r);
                }
                13 => lock(&self.counters).key_steps = at,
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
            From::Built => lock(&self.built[u]).take(),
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
            Some([uses]) => self.report_uses(u, uses, keys),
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
