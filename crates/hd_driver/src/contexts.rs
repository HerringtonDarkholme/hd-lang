//! What units reach, as sets over one shared persistent map, the same integer
//! trie as methods and impl directories use, and the view of the interfaces
//! that a set of units reads.
use hd_base::UnitId;
use hd_project::ModuleGraph;
use std::sync::Mutex;

#[derive(Clone, Default)]
pub struct UnitSet(hd_types::context_map::Map<()>);
impl UnitSet {
    #[must_use]
    pub fn singleton(unit: u32) -> Self {
        let mut map = hd_types::context_map::Map::default();
        map.insert(u128::from(unit), ());
        Self(map)
    }
    #[must_use]
    pub fn union(&self, other: &Self) -> Self {
        Self(self.0.left_union(&other.0))
    }
    pub(crate) fn contains(&self, unit: u32) -> bool {
        self.0.get(u128::from(unit)).is_some()
    }
    pub fn iter(&self) -> impl Iterator<Item = u32> + '_ {
        self.0.iter().filter_map(|(unit, ())| {
            super::work::context_item_step();
            // UnitSet inserts only u32 unit IDs.
            u32::try_from(unit).ok()
        })
    }
}

/// The units that a unit reaches, and those of them whose implementations
/// neither their trait nor their type leads to.
#[derive(Clone, Default)]
pub(crate) struct Reach {
    pub(crate) all: UnitSet,
    pub(crate) loose: UnitSet,
}

impl Reach {
    fn union(&self, other: &Self) -> Self {
        Self {
            all: self.all.union(&other.all),
            loose: self.loose.union(&other.loose),
        }
    }
}

/// The reach of each unit that a reader asked for, or that one of those
/// reaches, made once. The mutex prevents a second fold of one unit.
pub(crate) struct Contexts(Mutex<Vec<Option<Reach>>>);

impl Contexts {
    pub(crate) fn new(units: usize) -> Self {
        Self(Mutex::new(vec![None; units]))
    }

    /// What `starts` reach, where `own` gives what a unit adds to what those
    /// it uses reach. Cost: one step per unit and edge reached for the first
    /// time, and one union per edge that adds a unit.
    pub(crate) fn of(
        &self,
        graph: &ModuleGraph,
        starts: impl IntoIterator<Item = UnitId>,
        own: impl Fn(u32) -> Reach,
    ) -> Reach {
        let mut slots = super::lock(&self.0);
        let mut out = Reach::default();
        for start in starts {
            let mut stack = vec![(start, false)];
            while let Some((unit, ready)) = stack.pop() {
                if slots[unit.idx()].is_some() {
                    continue;
                }
                super::work::context_graph_step();
                let deps = &graph.uses[unit.idx()];
                if !ready {
                    stack.push((unit, true));
                    for &dep in deps.iter().rev() {
                        super::work::context_graph_step();
                        if slots[dep.idx()].is_none() {
                            stack.push((dep, false));
                        }
                    }
                    continue;
                }
                // The deepest dependency often already reaches the others.
                let deepest = deps
                    .iter()
                    .max_by_key(|u| graph.height.get(u.idx()).copied().unwrap_or(0));
                let mut inherited = deepest
                    .and_then(|u| slots[u.idx()].clone())
                    .unwrap_or_default();
                for dep in deps {
                    super::work::context_graph_step();
                    if !inherited.all.contains(dep.raw())
                        && let Some(reach) = &slots[dep.idx()]
                    {
                        inherited = inherited.union(reach);
                    }
                }
                slots[unit.idx()] = Some(own(unit.raw()).union(&inherited));
            }
            if !out.all.contains(start.raw())
                && let Some(reach) = &slots[start.idx()]
            {
                out = out.union(reach);
            }
        }
        out
    }
}

pub(crate) struct View<'r, 'a> {
    pub(crate) run: &'r super::Run<'a>,
    pub(crate) reach: Reach,
}

impl hd_iface::iface::InterfaceContext for View<'_, '_> {
    fn unit(&self, unit: UnitId) -> Option<&hd_iface::UnitIface> {
        self.reach.all.contains(unit.raw()).then_some(())?;
        self.run.iface_of(unit).map(|iface| &**iface)
    }

    fn iter(&self) -> Box<dyn Iterator<Item = &hd_iface::UnitIface> + '_> {
        let units = self.reach.all.iter();
        Box::new(units.filter_map(|u| Some(&**self.run.iface_of(UnitId::from_raw(u))?)))
    }

    /// One probe of the module table, not a scan of the units.
    fn module(&self, module: &str) -> Option<&hd_iface::UnitIface> {
        self.unit(self.run.table.unit_of_module(module)?)
    }
}
