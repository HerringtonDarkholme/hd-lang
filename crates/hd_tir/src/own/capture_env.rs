//! A plain closure runs while its caller holds its environment. An unchanged
//! by-value capture of a thin local reference holds the same address in its
//! environment and its entry slot. The closure's loan keeps that address
//! valid after a whole drop clears the slot, so a read already loaded
//! through the slot can keep borrowing the referent.
//! An immutable shared cell likewise remains owned by the caller-held
//! environment after the entry's cell handle drops. Mutation, a mutable
//! address, or a suspending closure does not supply that payload proof.

use hd_base::SliceSort as _;

use super::OwnCx;
use crate::ir::{Body, Root, Tag, Topology, local_flags, ref_word};

/// What the caller-held capture environment keeps alive after an entry drop.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum CaptureDrop {
    #[default]
    None,
    Referent,
    Cell,
}

impl CaptureDrop {
    pub(crate) fn preserves(self, dereferences: bool) -> bool {
        self == Self::Cell || self == Self::Referent && dereferences
    }
}

#[derive(Default)]
pub(crate) struct CaptureDrops {
    /// Rows of (sub-body, local, eligible). The same local ID can name
    /// separate entry slots in several sub-bodies.
    slots: Vec<(u32, u32, bool)>,
    by_inst: Vec<CaptureDrop>,
    cells: Vec<(u32, u32)>,
    stable: Vec<bool>,
    shared: Vec<bool>,
    stores: Vec<u32>,
}

impl CaptureDrops {
    /// Whole drops of captures whose caller-held environment proves the
    /// referent or payload stays alive. Sort rows once so a disqualifying
    /// reference row comes first for each slot and wins. Added cell-proof
    /// cost: O(L + I +
    /// C log C + D log C) for locals, instructions, captures and drops,
    /// with O(L + I + C) scratch; no per-read instruction scan.
    pub(crate) fn build(&mut self, b: &Body, cx: &dyn OwnCx, topo: &Topology) {
        self.slots.clear();
        self.by_inst.clear();
        self.cells.clear();
        self.stable.clear();
        self.shared.clear();
        self.stores.clear();
        if b.cap_local.is_empty() {
            return;
        }
        // cost: one local initialization and the existing instruction/capture
        // scan. Projected writes conservatively disqualify the root without
        // walking a projection per use. An immutable cell's payload is held by the caller's environment,
        // as a SIL load_borrow through project_box is held by its box owner.
        self.stable.extend(
            b.local_flags
                .iter()
                .map(|flags| flags & (local_flags::CAPTURED_ASSIGNED | local_flags::MUTATED) == 0),
        );
        self.shared.resize(b.local_ty.len(), false);
        self.stores.resize(b.local_ty.len(), 0);
        for (i, &tag) in b.tags.iter().enumerate() {
            let [a, w] = b.data[i];
            let sub = topo.sub[i];
            if matches!(tag, Tag::Store | Tag::Ref | Tag::IsUnique) {
                let place = b.view(a);
                if let Root::Local(local) = place.root {
                    let l = local as usize;
                    if tag == Tag::Store {
                        self.stores[l] += 1;
                        let initial = u32::from(b.local_flags[l] & local_flags::PARAM == 0);
                        self.stable[l] &= place.whole() && self.stores[l] <= initial;
                    } else if tag == Tag::Ref && w & ref_word::MUT != 0 || tag == Tag::IsUnique {
                        self.stable[l] = false;
                    }
                }
            }
            if tag == Tag::Closure {
                let record = b.record(w);
                let plain = !cx.function_suspends(b.ty[i]);
                for c in (record[0]..record[0] + record[1]).map(|c| c as usize) {
                    let local = b.cap_local[c];
                    let shared = b.cap_mode[c].shares();
                    let ty = b.local_ty[local.idx()];
                    if shared {
                        self.shared[local.idx()] = true;
                        let held =
                            plain && b.sub_flags[a as usize] & crate::ir::sub_flags::ONCE == 0;
                        self.stable[local.idx()] &= held;
                        if held {
                            self.cells.push((a, local.raw()));
                        }
                    }
                    if cx.reference_target(ty).is_some() && cx.plain_reference(ty) {
                        self.slots.push((a, local.raw(), plain && !shared));
                        if shared && sub != 0 {
                            self.slots.push((sub, local.raw(), false));
                        }
                    }
                }
            } else if sub != 0
                && matches!(tag, Tag::Store | Tag::Ref)
                && let Some(local) = b.local_in_place(a)
            {
                self.slots.push((sub, local.raw(), false));
            }
        }
        self.cells.retain(|&(_, local)| self.stable[local as usize]);
        self.cells.sort_stable();
        self.cells.dedup();
        self.slots.sort_stable();
        self.slots.dedup_by_key(|slot| (slot.0, slot.1));
        self.slots.retain(|slot| slot.2);
        if self.slots.is_empty() && self.cells.is_empty() {
            return;
        }
        self.by_inst
            .extend(b.tags.iter().enumerate().map(|(i, &tag)| {
                if tag != Tag::Drop {
                    return CaptureDrop::None;
                }
                let p = b.view(b.data[i][0]);
                let Root::Local(local) = p.root else {
                    return CaptureDrop::None;
                };
                if !p.whole() {
                    CaptureDrop::None
                } else if self.cells.binary_search(&(topo.sub[i], local)).is_ok() {
                    CaptureDrop::Cell
                } else if self
                    .slots
                    .binary_search(&(topo.sub[i], local, true))
                    .is_ok()
                {
                    CaptureDrop::Referent
                } else {
                    CaptureDrop::None
                }
            }));
    }

    pub(crate) fn at(&self, i: usize) -> CaptureDrop {
        self.by_inst.get(i).copied().unwrap_or_default()
    }

    /// No closure, reference or store can replace this shared cell's payload.
    pub(crate) fn immutable_cell(&self, local: usize) -> bool {
        self.shared.get(local) == Some(&true) && self.stable.get(local) == Some(&true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{BodyKind, CaptureMode, NONE, Place, TirBuilder, VerifyError};
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_types::Ty;
    use std::cell::Cell;

    struct Facts(Cell<usize>);
    crate::own::test_cx::own_cx!(
        Facts,
        [temporary_owner_name, counted, parts],
        lent = [pass, pass_value, received, may_write, holds_coll],
        {
            fn function_suspends(&self, ty: Ty) -> bool {
                self.0.set(self.0.get() + 1);
                ty == Ty(45)
            }
        }
    );

    fn body(width: usize, function: Ty) -> Result<Body, Vec<VerifyError>> {
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let outer = b.open_block();
        let local = b.local(Ty::STRING, Symbol::NONE, local_flags::PARAM, NodeIdx::NONE);
        let place = b.place(&Place::local(local));
        for _ in 0..width {
            let sub = b.open_sub(&[]);
            let inner = b.open_block();
            b.emit(
                Tag::Read,
                place,
                crate::ir::ReadMode::Use as u32,
                Ty::STRING,
                NodeIdx::NONE,
            );
            let root = b.close_block(inner, None, Ty::VOID, NodeIdx::NONE);
            b.capture(sub, local);
            b.close_sub(sub, root, function, NodeIdx::NONE);
        }
        let root = b.close_block(outer, None, Ty::VOID, NodeIdx::NONE);
        let mut body = b.finish(root, &vec![CaptureMode::Shared; width])?;
        // Model the entry drops added after checked TIR has verified.
        for (i, tag) in body.tags.iter_mut().enumerate() {
            if *tag == Tag::Read {
                *tag = Tag::Drop;
                body.data[i][1] = NONE;
                body.ty[i] = Ty::VOID;
            }
        }
        Ok(body)
    }

    #[test]
    fn a_shared_payload_survives_entry_drops_only_when_unchanged_and_plain()
    -> Result<(), Vec<VerifyError>> {
        let original = body(1, Ty(43))?;
        for flags in [0, local_flags::MUTATED, local_flags::CAPTURED_ASSIGNED] {
            let mut b = original.clone();
            b.local_flags[0] |= flags;
            let mut drops = CaptureDrops::default();
            drops.build(&b, &Facts(Cell::new(0)), &Topology::new(&b));
            assert_eq!(drops.immutable_cell(0), flags == 0);
            for (i, tag) in b.tags.iter().enumerate() {
                if *tag == Tag::Drop {
                    assert_eq!(drops.at(i) == CaptureDrop::Cell, flags == 0);
                }
            }
        }
        for (tag, word) in [
            (Tag::Store, NONE),
            (Tag::Ref, ref_word::MUT),
            (Tag::IsUnique, NONE),
        ] {
            let mut b = original.clone();
            for (i, current) in b.tags.iter_mut().enumerate() {
                if *current == Tag::Drop {
                    *current = tag;
                    b.data[i][1] = word;
                }
            }
            let mut drops = CaptureDrops::default();
            drops.build(&b, &Facts(Cell::new(0)), &Topology::new(&b));
            assert!(!drops.immutable_cell(0));
        }
        let mut once = original.clone();
        once.sub_flags[1] |= crate::ir::sub_flags::ONCE;
        let mut drops = CaptureDrops::default();
        drops.build(&once, &Facts(Cell::new(0)), &Topology::new(&once));
        assert!(!drops.immutable_cell(0));
        assert!(drops.by_inst.iter().all(|d| *d == CaptureDrop::None));
        let suspended = body(1, Ty(45))?;
        let mut drops = CaptureDrops::default();
        drops.build(&suspended, &Facts(Cell::new(0)), &Topology::new(&suspended));
        assert!(!drops.immutable_cell(0));
        assert!(drops.by_inst.iter().all(|d| *d == CaptureDrop::None));
        Ok(())
    }

    #[test]
    fn capture_queries_are_once_per_closure_at_tenfold_width() -> Result<(), Vec<VerifyError>> {
        for width in [100, 1000] {
            let b = body(width, Ty(43))?;
            let facts = Facts(Cell::new(0));
            let mut drops = CaptureDrops::default();
            drops.build(&b, &facts, &Topology::new(&b));
            assert_eq!(facts.0.get(), width);
            assert_eq!(drops.cells.len(), width);
            assert_eq!(
                drops
                    .by_inst
                    .iter()
                    .filter(|d| **d == CaptureDrop::Cell)
                    .count(),
                width
            );
        }
        Ok(())
    }
}
