//! Borrowed-parameter ownership follows argument identity, not inline nesting.
//! LLVM `InlineFunction`'s scoped alias metadata is the precedent; foreign
//! aliases and a second counted dereference retain their separate identity.

use crate::ir::{Body, NONE, Place, PlaceRoot, Proj, Ref, Tag, local_flags};
use hd_base::{HashMap, SliceSort as _};

#[derive(Default)]
pub(super) struct Owners {
    locals: Vec<u32>,
    values: Vec<u32>,
    origins: Vec<u32>,
    intervals: Vec<(u32, u32)>,
}

impl Owners {
    /// Cost: one instruction/local census and one pass over sparse parameter
    /// rows; each distinct referenced place word once. With n measured in
    /// instruction/operand words, O(n + inlined parameters), no caps.
    pub(super) fn new(b: &Body) -> Self {
        if b.inlined.borrowed.is_empty() {
            return Self::default();
        }
        let mut out = Self {
            locals: vec![0; b.local_ty.len()],
            values: vec![0; b.len()],
            origins: vec![0; b.len()],
            intervals: vec![(0, 0)],
        };
        let mut stores = vec![0u32; b.local_ty.len()];
        for i in 0..b.len() {
            super::super::flow::charge(1);
            if let Some((local, true)) = b.stored_local(i) {
                stores[local.idx()] += 1;
            }
        }
        let mut source = vec![0];
        for &(local, argument) in &b.inlined.borrowed {
            super::super::flow::charge(1);
            let Some(argument) = Ref(argument)
                .as_inst()
                .map(|i| i.0 as usize)
                .filter(|&i| i < b.len())
            else {
                continue;
            };
            if out.origins[argument] == 0 {
                out.origins[argument] = crate::ir::u32_of(out.intervals.len());
                out.intervals.push((0, 0));
                source.push(crate::ir::u32_of(argument));
            }
            if local.raw() != NONE
                && local.idx() < stores.len()
                && stores[local.idx()] == 1
                && b.local_flags[local.idx()]
                    & (local_flags::CAPTURED | local_flags::CAPTURED_ASSIGNED)
                    == 0
            {
                out.locals[local.idx()] = out.origins[argument];
            }
        }
        let mut parents = vec![0; out.intervals.len()];
        let mut prefixes: HashMap<u32, Option<PlaceRoot>> = HashMap::default();
        for i in 0..b.len() {
            super::super::flow::charge(1);
            let owner = if let Some(local) = b.local_read(i) {
                // Only the explicit copied parameter forwards this context.
                // A store into any ordinary local does not propagate it.
                out.locals[local.idx()]
            } else if b.same_value_coercion(i) {
                Ref(b.data[i][0])
                    .as_inst()
                    .map_or(0, |v| out.values[v.0 as usize])
            } else if b.tags[i] == Tag::Ref {
                let root = *prefixes.entry(b.data[i][0]).or_insert_with(|| {
                    let p = b.decode_place(b.data[i][0])?;
                    super::super::flow::charge(p.proj.len());
                    (p.proj.first() == Some(&Proj::Deref)
                        && p.proj[1..]
                            .iter()
                            .all(|s| matches!(s, Proj::Field(_) | Proj::Variant(_))))
                    .then_some(p.root)
                });
                root.map_or(0, |root| out.root(root))
            } else {
                0
            };
            let origin = out.origins[i];
            out.values[i] = if origin == 0 {
                owner
            } else {
                // An argument can depend only on an earlier borrowed
                // argument. Invalid/forward metadata stays foreign.
                parents[origin as usize] = if source[owner as usize] < crate::ir::u32_of(i) {
                    owner
                } else {
                    0
                };
                origin
            };
        }
        // Reuse the IR's linear counting-sort adjacency, without one
        // separately allocated child vector per borrowed parameter.
        super::super::flow::charge(parents.len()); // buckets' prefix sum
        let (at, children) = crate::ir::buckets(parents.len(), |node| {
            super::super::flow::charge(1);
            if node == 0 { NONE } else { parents[node] }
        });
        let (mut next, mut stack) = (0, vec![(0, false)]);
        while let Some((node, close)) = stack.pop() {
            super::super::flow::charge(1);
            if close {
                out.intervals[node as usize].1 = next;
            } else {
                out.intervals[node as usize].0 = next;
                next += 1;
                stack.push((node, true));
                stack.extend(
                    children[at[node as usize] as usize..at[node as usize + 1] as usize]
                        .iter()
                        .rev()
                        .map(|&n| (n, false)),
                );
            }
        }
        out
    }

    pub(super) fn place(&self, p: &Place) -> u32 {
        if self.intervals.is_empty() {
            return 0;
        }
        if p.proj.first() != Some(&Proj::Deref) {
            return 0;
        }
        self.root(p.root)
    }

    fn root(&self, root: PlaceRoot) -> u32 {
        match root {
            PlaceRoot::Local(local) => self.locals[local.idx()],
            PlaceRoot::Value(v) => v.as_inst().map_or(0, |i| self.values[i.0 as usize]),
            _ => 0,
        }
    }

    pub(super) fn label(&self, owner: u32) -> u32 {
        self.intervals.get(owner as usize).map_or(0, |r| r.0)
    }

    pub(super) fn scope(&self, origin: u32, from: u32) -> Option<(u32, u32)> {
        // A loan widened before its origin crosses a loop iteration. The
        // same static binding in another iteration is not this invocation.
        if from < origin {
            return None;
        }
        let owner = *self.origins.get(origin as usize)?;
        (owner != 0).then(|| self.intervals[owner as usize])
    }
}

/// Static range min/max, following ACL segtree's iterative build and prod.
/// Owner Euler labels in one subtree form one interval, so min/max suffices
/// to reject every foreign effect without walking all of a loan's accesses.
#[derive(Default)]
pub(super) struct Positions {
    pub(super) positions: Vec<u32>,
    owners: Vec<(u32, u32)>,
}

impl Positions {
    pub(super) fn new(mut rows: Vec<(u32, u32)>) -> Self {
        // These positions already required sorting in EffectIndex. Charge
        // that inherited O(k log k) work separately from the linear tree.
        rows.sort_stable_by(|a, b| {
            super::super::flow::charge(1);
            a.cmp(b)
        });
        let n = rows.len();
        let owned = rows.iter().any(|r| {
            super::super::flow::charge(1);
            r.1 != 0
        });
        let mut out = Self {
            positions: rows.iter().map(|r| r.0).collect(),
            owners: if owned {
                vec![(u32::MAX, 0); 2 * n]
            } else {
                Vec::new()
            },
        };
        if !owned {
            return out;
        }
        for (i, &(_, owner)) in rows.iter().enumerate() {
            super::super::flow::charge(1);
            out.owners[n + i] = (owner, owner);
        }
        for i in (1..n).rev() {
            super::super::flow::charge(1);
            out.owners[i] = Self::join(out.owners[2 * i], out.owners[2 * i + 1]);
        }
        out
    }

    fn join(a: (u32, u32), b: (u32, u32)) -> (u32, u32) {
        (a.0.min(b.0), a.1.max(b.1))
    }

    pub(super) fn foreign(
        &self,
        from: u32,
        to: u32,
        excluded: &[u32],
        scope: Option<(u32, u32)>,
    ) -> bool {
        let hits = |from, to| {
            if from >= to {
                return false;
            }
            let mut l = self.positions.partition_point(|&p| {
                super::super::flow::charge(1);
                p < from
            }) + self.positions.len();
            let mut r = self.positions.partition_point(|&p| {
                super::super::flow::charge(1);
                p < to
            }) + self.positions.len();
            if l == r {
                return false;
            }
            let Some((lo, hi)) = scope else { return true };
            if self.owners.is_empty() {
                return true;
            }
            let mut range = (u32::MAX, 0);
            while l < r {
                super::super::flow::charge(1);
                if l & 1 != 0 {
                    range = Self::join(range, self.owners[l]);
                    l += 1;
                }
                if r & 1 != 0 {
                    r -= 1;
                    range = Self::join(range, self.owners[r]);
                }
                l /= 2;
                r /= 2;
            }
            range.0 < lo || range.1 >= hi
        };
        // Production supplies only the origin, a constant split. Existing
        // sorted source exclusions remain supported without adding a growing
        // per-loan list of owned accesses or scanning matching effects.
        let mut from = from;
        for &origin in excluded {
            if origin >= from && origin < to {
                if hits(from, origin) {
                    return true;
                }
                from = origin.saturating_add(1);
            }
        }
        hits(from, to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{BodyKind, Coercion, ReadMode, TirBuilder};
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_types::Ty;

    fn chain(width: usize, depth: usize) -> Body {
        let mut b = TirBuilder::new(DefId::from_raw(0), BodyKind::Fn);
        let mut local = b.local(Ty::I32, Symbol::from_raw(0), 0, NodeIdx::NONE);
        let mut roles = Vec::new();
        for _ in 0..depth {
            let value = b.get(local, crate::ir::ReadMode::Copy, Ty::I32, NodeIdx::NONE);
            let arg = b.coerce(Coercion::Identity, 0, value, Ty::I32, NodeIdx::NONE);
            local = b.local(Ty::I32, Symbol::from_raw(0), 0, NodeIdx::NONE);
            b.set(local, arg, NodeIdx::NONE);
            roles.push((local, arg.0));
        }
        let word = b.place(&Place {
            root: PlaceRoot::Local(local),
            proj: std::iter::once(Proj::Deref)
                .chain((0..20).map(Proj::Field))
                .collect(),
        });
        for _ in 0..width {
            b.emit(Tag::Ref, word, 0, Ty::I32, NodeIdx::NONE);
        }
        let copy = b.local(Ty::I32, Symbol::from_raw(0), 0, NodeIdx::NONE);
        let value = b.get(local, crate::ir::ReadMode::Copy, Ty::I32, NodeIdx::NONE);
        b.set(copy, value, NodeIdx::NONE);
        b.get(copy, crate::ir::ReadMode::Copy, Ty::I32, NodeIdx::NONE);
        // These raw internal owner tests do not model type layout; only
        // the place/value identity census is under test.
        let mut body = b.body_mut().clone();
        body.inlined.borrowed = roles;
        for i in 0..body.len() {
            if body.tags[i] == Tag::Read {
                body.data[i][1] = ReadMode::Borrow as u32;
            }
        }
        body
    }

    #[test]
    fn nested_borrowed_parameter_chain_does_not_forward_named_copies() -> Result<(), &'static str> {
        let b = chain(100, 20);
        let owners = Owners::new(&b);
        let first = b.inlined.borrowed[0].1;
        let last = b.inlined.borrowed[19].1;
        let (lo, hi) = owners
            .scope(first, first)
            .ok_or("generated first origin absent")?;
        let (nested, end) = owners
            .scope(last, last)
            .ok_or("generated last origin absent")?;
        assert!(lo < nested && end <= hi);
        assert!(owners.scope(last, first).is_none());
        assert_eq!(owners.values[b.len() - 1], 0);
        Ok(())
    }

    #[test]
    fn provenance_work_is_linear_for_shared_prefix_width_and_unbounded_depth() {
        for depth in [20, 1000] {
            let mut previous = 0;
            for width in [100, 1000] {
                let mut b = chain(width, depth);
                let (_, work) = super::super::super::flow::work::measure(|| Owners::new(&b));
                let words = b.len() + b.extra.len() + b.local_ty.len() + b.inlined.borrowed.len();
                assert!(work <= 8 * words, "{width}/{depth}: {work}/{words}");
                if previous != 0 {
                    assert!(work <= previous * 10);
                }
                previous = work;
                b.inlined.borrowed.clear();
                let (_, empty) = super::super::super::flow::work::measure(|| Owners::new(&b));
                assert_eq!(empty, 0);
            }
        }
    }

    #[test]
    fn every_parameter_in_one_wide_copy_retains_its_own_identity() -> Result<(), &'static str> {
        for width in [100, 1000] {
            let mut b = TirBuilder::new(DefId::from_raw(0), BodyKind::Fn);
            let external = b.local(Ty::I32, Symbol::from_raw(0), 0, NodeIdx::NONE);
            let mut roles = Vec::new();
            for _ in 0..width {
                let arg = b.get(external, crate::ir::ReadMode::Copy, Ty::I32, NodeIdx::NONE);
                let parameter = b.local(Ty::I32, Symbol::from_raw(0), 0, NodeIdx::NONE);
                b.set(parameter, arg, NodeIdx::NONE);
                roles.push((parameter, arg.0));
            }
            let mut body = b.body_mut().clone();
            body.inlined.borrowed = roles;
            let (owners, work) = super::super::super::flow::work::measure(|| Owners::new(&body));
            assert!(work <= 8 * (body.len() + body.extra.len() + body.local_ty.len() + width));
            for (k, &(local, origin)) in body.inlined.borrowed.iter().enumerate() {
                let scope = owners
                    .scope(origin, origin)
                    .ok_or("generated parameter origin absent")?;
                assert_eq!(scope.1 - scope.0, 1);
                assert_eq!(owners.label(owners.locals[local.idx()]), scope.0);
                assert_eq!(owners.origins[origin as usize] as usize, k + 1);
            }
        }
        Ok(())
    }

    #[test]
    fn range_index_handles_foreign_duplicates_exclusions_and_empty_ranges() {
        let rows: Vec<_> = (0..64).map(|i| (i / 2, i % 7)).collect();
        let positions = Positions::new(rows.clone());
        for from in 0..34 {
            for to in 0..34 {
                for scope in [None, Some((1, 7)), Some((2, 4))] {
                    let expected = from < to
                        && rows.iter().any(|&(pos, owner)| {
                            pos >= from
                                && pos < to
                                && pos != 11
                                && scope.is_none_or(|(lo, hi)| owner < lo || owner >= hi)
                        });
                    assert_eq!(
                        positions.foreign(from, to, &[11], scope),
                        expected,
                        "{from}..{to} {scope:?}"
                    );
                }
            }
        }
    }
}
