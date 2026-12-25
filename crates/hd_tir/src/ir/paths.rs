//! Projections below a root, shared by the checker, verifier and ownership.
//! As in rustc's `MovePathLookup`, one edge per (parent, projection). Roots
//! stay with the caller: a checker loan and an owned value have different
//! notions of the same root. A body rewrite can change the word naming a
//! place without invalidating its interned sequence of projections.
//!
//! Borrowed paths (including `PlaceView::steps`) compare in place. Retained
//! paths use `PathId` so extending a chain never copies the prefix.

use super::{Place, Proj, u32_of};
use hd_base::HashMap;

impl Place {}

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
        for (i, &a) in paths.iter().enumerate() {
            for (j, &b) in paths.iter().enumerate() {
                assert_eq!(
                    table.may_alias_storage(ids[i], ids[j]),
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
    fn deep_chains_share_prefixes_and_stop_at_a_dereference() {
        for n in [8, 32_768] {
            let mut table = Paths::default();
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
