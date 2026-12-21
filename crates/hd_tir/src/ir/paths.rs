//! Projections below a root, shared by the checker, verifier and ownership.
//! As in rustc's `MovePathLookup`, one edge per (parent, projection). Roots
//! stay with the caller: a checker loan and an owned value have different
//! notions of the same root. A body rewrite can change the word naming a
//! place without invalidating its interned sequence of projections.
//!
//! Borrowed paths (including `PlaceView::steps`) compare in place. Retained
//! paths use `PathId` so extending a chain never copies the prefix.

use super::{Place, PlaceRoot, Proj, u32_of};
use hd_base::HashMap;

pub(super) fn same_root(a: PlaceRoot, b: PlaceRoot) -> bool {
    match (a, b) {
        (PlaceRoot::Global(x, _), PlaceRoot::Global(y, _)) => x == y,
        _ => a == b,
    }
}

impl Place {
    pub(super) fn behind(&self) -> bool {
        matches!(self.root, PlaceRoot::Ptr(_)) || self.proj.contains(&Proj::Deref)
    }

    pub(super) fn reachable(&self, addressed: &[bool]) -> bool {
        self.behind()
            || match self.root {
                PlaceRoot::Global(..) => true,
                PlaceRoot::Local(l) => addressed.get(l.idx()).copied().unwrap_or(true),
                PlaceRoot::Value(_) | PlaceRoot::Ptr(_) => false,
            }
    }

    /// With different roots, one place must go through a reference and
    /// the other be reachable by one. A temporary alone cannot be reached.
    pub(super) fn may_alias_storage(&self, other: &Self, addressed: &[bool]) -> bool {
        if same_root(self.root, other.root) {
            return may_alias_storage(self.proj.iter().copied(), other.proj.iter().copied());
        }
        (self.behind() && other.reachable(addressed))
            || (other.behind() && self.reachable(addressed))
    }
}

/// A different field separates both relations. Distinct variants cannot
/// both be live but their storage is exclusive under ref.excl.place.
/// Mixed kinds at a depth cannot prove disjointness.
fn separates(a: Proj, b: Proj, variants: bool) -> bool {
    match (a, b) {
        (Proj::Field(x), Proj::Field(y)) => x != y,
        (Proj::Variant(x), Proj::Variant(y)) => variants && x != y,
        _ => false,
    }
}

/// Can a live value of one place be observed through the other?
pub fn may_alias_storage(
    a: impl IntoIterator<Item = Proj>,
    b: impl IntoIterator<Item = Proj>,
) -> bool {
    !a.into_iter().zip(b).any(|(x, y)| separates(x, y, true))
}

/// Whether the exclusivity rule treats two paths from the same root as overlapping.
#[must_use]
pub fn spec_overlap(a: &[Proj], b: &[Proj]) -> bool {
    !a.iter().zip(b).any(|(&x, &y)| separates(x, y, false))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
/// A projection prefix in one body's [`Paths`]. Only `ROOT` is portable
/// across tables.
pub struct PathId(u32);

impl PathId {
    pub const ROOT: Self = Self(0);
}

#[derive(Default)]
/// Interned projections for one body. The root identity is stored by
/// the caller, so unrelated locals may share the same projection ID.
pub struct Paths {
    edges: HashMap<(PathId, Proj), PathId>,
    nodes: Vec<Node>,
}

struct Node {
    parent: PathId,
    step: Proj,
    depth: u32,
}

impl Paths {
    pub(crate) fn clear(&mut self) {
        self.edges.clear();
        self.nodes.clear();
    }

    fn node(&self, id: PathId) -> &Node {
        &self.nodes[id.0 as usize - 1]
    }

    fn depth(&self, id: PathId) -> u32 {
        if id == PathId::ROOT {
            0
        } else {
            self.node(id).depth
        }
    }

    /// Extend a prefix of this table by a single normalized projection.
    pub fn push(&mut self, parent: PathId, step: Proj) -> PathId {
        let depth = self.depth(parent) + 1;
        *self.edges.entry((parent, step)).or_insert_with(|| {
            self.nodes.push(Node {
                parent,
                step,
                depth,
            });
            PathId(u32_of(self.nodes.len()))
        })
    }

    /// Strip the part behind the first dereference for analyses of the
    /// value itself. Return whether the path names the whole access.
    pub(crate) fn in_place(
        &mut self,
        mut id: PathId,
        steps: impl IntoIterator<Item = Proj>,
    ) -> (PathId, bool) {
        // cost: one hash probe per step before the first dereference.
        for step in steps {
            if step == Proj::Deref {
                return (id, false);
            }
            id = self.push(id, step);
        }
        (id, true)
    }

    fn truncate(&self, mut id: PathId, depth: u32) -> PathId {
        // cost: each parent link lowers the depth by one.
        while self.depth(id) > depth {
            id = self.node(id).parent;
        }
        id
    }

    pub(crate) fn covers(&self, prefix: PathId, id: PathId) -> bool {
        self.truncate(id, self.depth(prefix)) == prefix
    }

    /// The first step after a strict prefix. Copy updates use it to
    /// exclude fields that the update replaces.
    pub(crate) fn after(&self, prefix: PathId, id: PathId) -> Option<Proj> {
        let node_id = self.truncate(id, self.depth(prefix) + 1);
        if node_id == PathId::ROOT {
            return None;
        }
        let node = self.node(node_id);
        (node.parent == prefix).then_some(node.step)
    }

    /// Compare paths interned in this table under an already matched root.
    #[must_use]
    pub fn may_alias_storage(&self, mut a: PathId, mut b: PathId) -> bool {
        if a == b {
            return true;
        }
        let common = self.depth(a).min(self.depth(b));
        a = self.truncate(a, common);
        b = self.truncate(b, common);
        // cost: compare aligned steps back to the shared prefix. Equal
        // depth means both paths reach the empty path at the same time.
        while a != b {
            let (x, y) = (self.node(a), self.node(b));
            if separates(x.step, y.step, true) {
                return false;
            }
            a = x.parent;
            b = y.parent;
        }
        true
    }
}

/// A bit for each (root, path), indexed by the prefixes of the paths
/// actually named by this analysis. This is separate from Paths because
/// passes share projections but assign different bits and root numbers.
#[derive(Default)]
pub(crate) struct PathBits {
    exact: HashMap<(u32, PathId), u32>,
    below: HashMap<(u32, PathId, Kind), Vec<(PathId, u32)>>,
}

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
enum Kind {
    Field,
    Variant,
    Deref,
}
impl Kind {
    fn of(step: Proj) -> Self {
        match step {
            Proj::Field(_) => Self::Field,
            Proj::Variant(_) => Self::Variant,
            Proj::Deref => Self::Deref,
        }
    }
}

impl PathBits {
    pub(crate) fn clear(&mut self) {
        self.exact.clear();
        self.below.clear();
    }

    pub(crate) fn get(&self, root: u32, path: PathId) -> Option<u32> {
        self.exact.get(&(root, path)).copied()
    }

    pub(crate) fn bind(&mut self, paths: &Paths, root: u32, path: PathId, bit: u32) -> u32 {
        *self.exact.entry((root, path)).or_insert_with(|| {
            let mut id = path;
            // cost: one constant-sized record per named prefix, no prefix copies.
            while id != PathId::ROOT {
                let node = paths.node(id);
                self.below
                    .entry((root, node.parent, Kind::of(node.step)))
                    .or_default()
                    .push((path, bit));
                id = node.parent;
            }
            bit
        })
    }

    /// Visit the path and its descendants (covered), then strict
    /// ancestors and any mixed-kind siblings that might alias it.
    pub(crate) fn aliases(
        &self,
        paths: &Paths,
        root: u32,
        path: PathId,
        mut visit: impl FnMut(u32, bool),
    ) {
        if self.exact.is_empty() {
            return;
        }
        let mut id = path;
        let mut child = None;
        // cost: three kinds per depth plus results. Only mismatched kinds
        // need a full comparison; typed siblings of one kind are disjoint.
        loop {
            if let Some(&bit) = self.exact.get(&(root, id)) {
                visit(bit, child.is_none());
            }
            for kind in [Kind::Field, Kind::Variant, Kind::Deref] {
                if Some(kind) == child {
                    continue;
                }
                if let Some(bits) = self.below.get(&(root, id, kind)) {
                    for &(other, bit) in bits {
                        if child.is_none() || paths.may_alias_storage(path, other) {
                            visit(bit, child.is_none());
                        }
                    }
                }
            }
            if id == PathId::ROOT {
                break;
            }
            let node = paths.node(id);
            child = Some(Kind::of(node.step));
            id = node.parent;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Proj::{Deref, Field, Variant};

    #[test]
    fn storage_and_exclusivity_agree_except_for_distinct_variants() {
        let paths: &[&[Proj]] = &[
            &[],
            &[Field(0)],
            &[Field(1)],
            &[Variant(0)],
            &[Variant(1)],
            &[Deref],
            &[Deref, Field(1)],
            &[Deref, Field(2)],
        ];
        let mut table = Paths::default();
        let ids: Vec<_> = paths
            .iter()
            .map(|path| path.iter().fold(PathId::ROOT, |p, &s| table.push(p, s)))
            .collect();
        let mut index = PathBits::default();
        for (k, &id) in ids.iter().enumerate() {
            assert_eq!(index.bind(&table, 7, id, u32_of(k)), u32_of(k));
            assert_eq!(index.bind(&table, 7, id, 99), u32_of(k));
        }
        for (i, &a) in paths.iter().enumerate() {
            let mut hits = vec![None; ids.len()];
            index.aliases(&table, 7, ids[i], |bit, covered| {
                assert_eq!(hits[bit as usize].replace(covered), None);
            });
            for (j, &b) in paths.iter().enumerate() {
                let storage = may_alias_storage(a.iter().copied(), b.iter().copied());
                assert_eq!(hits[j], storage.then(|| b.starts_with(a)));
                assert_eq!(storage, table.may_alias_storage(ids[i], ids[j]));
                assert_eq!(
                    storage,
                    !matches!((i, j), (1, 2) | (2, 1) | (3, 4) | (4, 3) | (6, 7) | (7, 6))
                );
                assert_eq!(
                    spec_overlap(a, b),
                    !matches!((i, j), (1, 2) | (2, 1) | (6, 7) | (7, 6))
                );
                assert_eq!(table.covers(ids[i], ids[j]), b.starts_with(a));
                assert_eq!(
                    table.after(ids[i], ids[j]),
                    b.strip_prefix(a).and_then(|p| p.first().copied())
                );
            }
        }
    }

    #[test]
    fn an_index_stores_one_row_per_named_step_and_skips_sibling_fields() {
        for (width, depth) in [(64, 1), (1000, 20), (1, 32768)] {
            let mut table = Paths::default();
            let mut bits = PathBits::default();
            let mut prefix = PathId::ROOT;
            for k in 0..depth {
                prefix = table.push(prefix, Field(k));
            }
            for k in 0..width {
                let path = table.push(prefix, Field(k));
                assert_eq!(bits.bind(&table, 0, path, k), k);
            }
            assert_eq!(table.nodes.len(), (depth + width) as usize);
            let rows = bits.below.values().map(Vec::len).sum::<usize>();
            assert_eq!(rows, (width * (depth + 1)) as usize);
            let mut visits = 0;
            for k in 0..width {
                let path = table.push(prefix, Field(k));
                bits.aliases(&table, 0, path, |bit, covered| {
                    visits += 1;
                    assert!(covered);
                    assert_eq!(bit, k);
                });
            }
            assert_eq!(visits, width);
        }
    }

    #[test]
    fn deep_chains_share_prefixes_and_stop_at_a_dereference() {
        let mut table = Paths::default();
        for n in [8, 32_768] {
            table.clear();
            let (prefix, exact) = table.in_place(PathId::ROOT, (0..n).map(Field));
            assert!(exact);
            let (again, exact) =
                table.in_place(PathId::ROOT, (0..n).map(Field).chain([Deref, Field(9)]));
            assert!(!exact);
            assert_eq!(prefix, again);
            assert_eq!(table.nodes.len(), n as usize);
            assert!(table.covers(PathId::ROOT, prefix));
            assert!(table.may_alias_storage(prefix, PathId::ROOT));
        }
    }
}
