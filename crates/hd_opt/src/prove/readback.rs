//! Forward integer stores through checked buffer offsets (#3172).
//! Like LLVM GVN's `AnalyzeLoadAvailability`, take the value of a
//! must-alias store. Only the last memory writer in the same loop
//! qualifies. The header and the room it owns are disjoint, so the
//! store changes neither the pointer nor the bound. Other writes
//! invalidate the whole fact, including calls with unknown effects.
//!
//! Cost: run in the loop-load census. Each step uses a bounded place shape,
//! memoized scalar sources and binary searches in the preceding guards
//! and local stores. O(n log n) time, O(n) space, no separate splice.

use super::{Cx, Lists, Topology, load_reuse, loop_loads, new_local};
use hd_tir::ir::{Body, NONE, Proj, ReadMode, Ref, Root, Tag, place, u32_of};
use hd_tir::own::BatchInsert;
use hd_types::{Prim, Ty};

#[derive(PartialEq, Eq)]
struct Key {
    root: usize,
    pointer: [u32; 2],
    indirect: bool,
    index: Index,
    version: usize,
}

#[derive(PartialEq, Eq)]
enum Index {
    Value(u32),
    Local(usize, usize),
}

/// A guard records its If row and the field supplying the bound.
/// The key already fixes the object and its current version.
struct Access {
    key: Key,
    guard: Option<(usize, u32)>,
    ty: Ty,
}

impl Lists<'_> {
    fn version(&self, local: usize, at: usize) -> usize {
        self.sets.stores[local].partition_point(|&(s, _)| (s as usize) < at)
    }

    /// Bounds and address equality are distinct. A passing check
    /// dominates the offset, which must execute to supply the address.
    /// Only a single panic arm proves that the check cannot rejoin.
    fn element_guard(
        &self,
        key: &Key,
        offset: usize,
        index: u32,
        guards: &[usize],
        stable: impl Fn(usize) -> bool,
    ) -> Option<(usize, u32)> {
        let b = self.b;
        let pos = guards.partition_point(|&i| i < offset);
        let &guard = guards.get(pos.checked_sub(1)?)?;
        if !stable(guard) || !self.dominates(u32_of(guard), u32_of(offset)) {
            return None;
        }
        let [then, NONE] = *b.record(b.data[guard][1]) else {
            return None;
        };
        if b.record(b.data[then as usize][0]).len() != 1 {
            return None;
        }
        let [idx, len] = loop_loads::guard_shape(self, u32_of(guard))?;
        let values = self.facts.counters(b);
        let len = Ref(values.source(len)).as_inst()?.0 as usize;
        if values.source(idx) != index || b.tags[len] != Tag::Read || !stable(len) {
            return None;
        }
        let n = b.view(b.data[len][0]);
        if !matches!(n.root, Root::Local(l) if l as usize == key.root) {
            return None;
        }
        let mut ns = n.steps(b);
        if key.indirect && ns.next() != Some(Proj::Deref) {
            return None;
        }
        let (Some(Proj::Field(bound)), None) = (ns.next(), ns.next()) else {
            return None;
        };
        Some((guard, bound))
    }

    /// Match a typed reference to a whole element of a buffer owned
    /// by an unexposed local or a fixed mutable parameter.
    fn element(&self, at: usize, guards: &[usize], kills: &[u32]) -> Option<Access> {
        let b = self.b;
        let src = |x| self.facts.counters(b).source(x);
        let inst = |x| Some(Ref(src(x)).as_inst()?.0 as usize);
        let dest = b.view(b.data[at][0]);
        let Root::Value(r) = dest.root else {
            return None;
        };
        if !dest.steps(b).eq([Proj::Deref]) {
            return None;
        }
        let write = b.tags[at] == Tag::Store;
        let ty = if write {
            b.value_ty(b.data[at][1])?
        } else {
            b.ty[at]
        };
        if !Prim::ALL.get(ty.0 as usize).is_some_and(|p| p.is_integer()) {
            return None;
        }
        let cast = inst(r)?;
        let op = if write { "ptr_mut" } else { "ptr_ref" };
        if self.intrinsic(u32_of(cast)).as_deref() != Some(op) {
            return None;
        }
        let [ptr] = *b.call_args(cast) else {
            return None;
        };
        let offset = inst(ptr)?;
        if self.intrinsic(u32_of(offset)).as_deref() != Some("ptr_offset") {
            return None;
        }
        let [base, index] = *b.call_args(offset) else {
            return None;
        };
        let base = inst(base)?;
        if b.tags[base] != Tag::Read {
            return None;
        }
        let word = b.data[base][0];
        let p = b.view(word);
        let Root::Local(k) = p.root else { return None };

        let root = k as usize;
        let mut ps = p.steps(b);
        let mut first = ps.next()?;
        let indirect = first == Proj::Deref;
        if indirect {
            if !self.cx.mutable_ref(b.local_ty[root])
                || !load_reuse::fixed(b, self.sets, self.cell, root)
            {
                return None;
            }
            first = ps.next()?;
        } else if !self.plain_index_local(root) {
            return None;
        }
        let (Proj::Field(a), Some(Proj::Field(c)), None) = (first, ps.next(), ps.next()) else {
            return None;
        };
        if !self.cx.room_pointer(b, word) {
            return None;
        }
        let version = self.version(root, at);
        let stable = |i: usize| {
            i < at
                && self.topo.loop_of[i] == self.topo.loop_of[at]
                && kills[i] == kills[at]
                && self.topo.sub[i] == self.topo.sub[at]
                && self.version(root, i) == version
        };
        if !stable(base) || !stable(offset) || !stable(cast) {
            return None;
        }
        // Two reads of a mutable index agree only within a single
        // version. For a computed value require the same definition.
        let source = src(index);
        if b.value_ty(source) != Some(super::usize_ty()) {
            return None;
        }
        let index = if let Some(local) = super::read_local(b, source) {
            if !self.plain_index_local(local)
                || self.topo.sub[source as usize] != self.topo.sub[at]
                || self.topo.loop_of[source as usize] != self.topo.loop_of[at]
            {
                return None;
            }
            Index::Local(local, self.version(local, source as usize))
        } else {
            Index::Value(source)
        };
        let key = Key {
            root,
            indirect,
            pointer: [a, c],
            index,
            version,
        };
        let guard = self.element_guard(&key, offset, source, guards, stable);
        Some(Access { key, guard, ty })
    }
}

#[derive(Default)]
pub(super) struct Available {
    guards: Vec<usize>,
    last: Option<(usize, Access)>,
    changes: Vec<(usize, usize, Option<usize>)>,
}

impl Available {
    /// A writer starts a new memory generation. Consult the prefix
    /// even for skipped rows (a nested closure or an await body).
    pub(super) fn visit(&mut self, lists: &Lists<'_>, i: usize, kills: &[u32]) {
        let b = lists.b;
        let topo = lists.topo;
        if b.tags[i] == Tag::If {
            self.guards.push(i);
        }
        if kills[i + 1] != kills[i] {
            self.last = None;
            if b.tags[i] == Tag::Store
                && let Some(a) = lists.element(i, &self.guards, kills)
            {
                self.last = Some((i, a));
            }
        } else if b.tags[i] == Tag::Read
            && b.data[i][1] == ReadMode::Copy as u32
            && let Some((s, a)) = &self.last
            && a.ty == b.ty[i]
            && kills[*s + 1] == kills[i]
            && topo.sub[*s] == topo.sub[i]
            && topo.loop_of[*s] == topo.loop_of[i]
            && lists.dominates(u32_of(*s), u32_of(i))
            && let Some(next) = lists.element(i, &self.guards, kills)
            && next.key == a.key
        {
            let guard = a.guard.zip(next.guard).and_then(|((_, x), (g, y))| {
                (x == y && lists.dominates(u32_of(*s), u32_of(g))).then_some(g)
            });
            self.changes.push((*s, i, guard));
        }
    }

    /// Keep the actual store and evaluate its operand exactly once.
    /// Allocate one temporary only when a later load will use it.
    pub(super) fn apply(
        self,
        b: &mut Body,
        cx: &dyn Cx,
        topo: &Topology,
        inserts: &mut Vec<BatchInsert>,
        decided: &mut Vec<u32>,
    ) {
        // Cost: one visit per replaced read and two insertions per
        // distinct store. Reads are grouped by the last memory writer.
        let mut saved = None;
        for (s, i, g) in self.changes {
            let local = if let Some((prev, l)) = saved
                && prev == s
            {
                l
            } else {
                let ty = b.ty[i];
                let syn = b.syn[s];
                let l = new_local(b, ty, cx.load_name(), syn) | place::BARE_LOCAL;
                let read = u32_of(b.len() + inserts.len() + 1);
                for (tag, data, ty) in [
                    (Tag::Store, [l, b.data[s][1]], Ty::VOID),
                    (Tag::Read, [l, ReadMode::Copy as u32], ty),
                ] {
                    inserts.push(BatchInsert {
                        block: topo.blk[s],
                        pos: topo.pos[s],
                        tag,
                        data,
                        ty,
                        syn,
                    });
                }
                b.data[s][1] = read;
                saved = Some((s, l));
                l
            };
            b.data[i][0] = local;
            if let Some(g) = g {
                decided.push(u32_of(g));
            }
        }
    }
}
