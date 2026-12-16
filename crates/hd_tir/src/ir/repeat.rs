//! Copy disjoint selected regions of a checked body into that body.
//!
//! Like LLVM's `cloneBasicBlock` and `RemapInstruction`, assign every copied
//! instruction a destination before remapping operands. Here a region is
//! a list of rows in evaluation order. The client chooses live rows and
//! rewrites the corresponding branch and block records before copying.
//! Original local storage survives across copies. Labels defined inside
//! the region are private to each copy. An exit to an outer label keeps
//! its original destination.

use hd_base::HashMap;

use super::{Body, NONE, Phase, Ref, Remap, SideRows, Topology, copy_rows, grow, u32_of};

/// Sparse index shared by every copy of a body. Construction visits the
/// side tables once. Repeating a region costs its own rows, record words
/// and side rows, independent of the number of unselected alternatives.
pub struct Regions {
    groups: HashMap<u32, usize>,
    side: Vec<SideRows>,
    checked: bool,
}

impl Regions {
    #[must_use]
    pub fn new(body: &Body) -> Self {
        let mut groups = HashMap::default();
        for word in body
            .fallback
            .iter()
            .map(|r| r[0])
            .chain(body.held_args.iter().map(|r| r.0))
            .chain(body.loan_slots.iter().map(|r| r.call))
            .chain(body.inlined.borrowed.iter().map(|r| r.1))
        {
            charge(1);
            if Ref(word).as_inst().is_some() {
                // Group zero is for declaration roles without a source
                // instruction. Those stay on the original function.
                let next = groups.len() + 1;
                groups.entry(word).or_insert(next);
            }
        }
        let side = SideRows::group(body, groups.len() + 1, |i| {
            charge(1);
            groups.get(&i).copied().unwrap_or(0)
        });
        let checked = body.phase == Phase::Checked
            && body.exit_drops.is_empty()
            && body.storage.is_empty()
            && body.cancel.is_empty()
            && body.forwarded_reads.is_empty()
            && body.tail_calls.is_empty()
            && body.exit_tree.is_empty()
            && body.exits.is_empty()
            && body.exit_empty.is_empty();
        Self {
            groups,
            side,
            checked,
        }
    }

    /// Count side entries and loan projection words attached to a row.
    /// Query once per input row when pricing repeated regions.
    #[must_use]
    pub fn side_cost(&self, row: u32) -> usize {
        let Some(&group) = self.groups.get(&row) else {
            return 0;
        };
        let side = &self.side[group];
        side.borrowed.len()
            + side.fallback.len()
            + side.held.len()
            + side
                .loan_slots
                .iter()
                .map(|s| 1 + s.path.len())
                .sum::<usize>()
    }

    /// Append one region. `out` started as a copy of `source`, so the
    /// two still agree on the old numbers, constants, locals and labels.
    /// Only the live records may differ. Caller reorders all copies in
    /// a single batch before running ownership elaboration.
    ///
    /// # Errors
    /// A duplicate/out-of-range row, an ownership-lowered source, or a
    /// malformed instruction, record, local or label. The source must be
    /// checked TIR: ownership and cancellation tables are not region-local.
    /// Rows containing block records must include all their live members;
    /// the client prunes those records before copying. Unselected value
    /// definitions and enclosing labels intentionally remain shared.
    /// Discard `out` if `copy_rows` fails partway through an append.
    pub fn append(
        &self,
        source: &Body,
        topo: &Topology,
        rows: &[u32],
        out: &mut Body,
    ) -> Result<(), String> {
        if !self.checked || source.phase != Phase::Checked {
            return Err("regions require pre-ownership checked TIR".into());
        }
        if out.len() < source.len() {
            return Err("region output must retain the source instruction prefix".into());
        }
        let start = out.len();
        let mut map = RegionMap::default();
        let mut copies = Vec::with_capacity(rows.len());
        for (offset, &row) in rows.iter().enumerate() {
            charge(1);
            let Some(_) = topo
                .label_of
                .get(row as usize)
                .filter(|_| (row as usize) < source.len())
            else {
                return Err(format!("region row {row} outside source topology"));
            };
            let target = u32_of(start + offset);
            copies.push((row, target));
            if map.rows.insert(row, target).is_some() {
                return Err(format!("duplicate region row {row}"));
            }
        }
        // Validate all rows before changing output, then allocate private labels.
        for &(row, target) in &copies {
            let label = topo.label_of[row as usize];
            if label != NONE {
                map.labels.insert(label, u32_of(out.label_inst.len()));
                out.label_inst.push(target);
            }
        }
        grow(out, start + rows.len());
        let extra = out.extra.len();
        copy_rows(source, &copies, out, &mut map)?;
        // Each fresh record word is copied and visited a bounded number of
        // times by copy_rows; meter that actual copied volume, not source size.
        charge(out.extra.len() - extra);
        for row in rows {
            if let Some(&group) = self.groups.get(row) {
                let side = &self.side[group];
                charge(self.side_cost(*row));
                side.copy(out, &mut map)?;
            }
        }
        Ok(())
    }
}

#[derive(Default)]
struct RegionMap {
    rows: HashMap<u32, u32>,
    labels: HashMap<u32, u32>,
}

impl Remap for RegionMap {
    fn inst(&self, w: u32) -> Option<u32> {
        charge(1);
        Some(self.rows.get(&w).copied().unwrap_or(w))
    }

    fn label(&mut self, _: &mut Body, w: u32) -> Option<u32> {
        charge(1);
        Some(self.labels.get(&w).copied().unwrap_or(w))
    }
}

// Logical work includes visited remap operands and newly copied record/side
// words. Disabled in production; no callback or counter in the hot copier.
#[inline]
fn charge(n: usize) {
    #[cfg(test)]
    WORK.with(|w| w.set(w.get() + n));
    #[cfg(not(test))]
    let _ = n;
}
#[cfg(test)]
thread_local! { static WORK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        BodyKind,
        ir::{ReadMode, Tag, TirBuilder, local_flags},
    };
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_types::Ty;

    fn chain(width: usize) -> (Body, Vec<u32>) {
        let mut b = TirBuilder::new(DefId::from_raw(41), BodyKind::Fn);
        let root = b.open_block();
        let local = b.local(Ty::I32, Symbol::NONE, local_flags::PARAM, NodeIdx::NONE);
        let mut value = b.get(local, ReadMode::Copy, Ty::I32, NodeIdx::NONE);
        let one = b.const_value(Ty::I32, 1);
        for _ in 0..width {
            value = b.prim(0, &[value, one], Ty::I32, NodeIdx::NONE);
        }
        let root = b.close_block(root, Some(value), Ty::I32, NodeIdx::NONE);
        let body = b.finish(root, &[]).expect("valid primitive chain");
        let rows = (0..body.len()).map(u32_of).collect();
        (body, rows)
    }

    #[test]
    fn region_remaps_internal_values_and_records_but_shares_locals() {
        let (source, rows) = chain(4);
        let mut out = source.clone();
        let topo = Topology::new(&source);
        let base = out.len();
        Regions::new(&source)
            .append(&source, &topo, &rows, &mut out)
            .unwrap();
        assert_eq!(out.len(), base * 2);
        assert_eq!(out.local_ty, source.local_ty);
        assert_eq!(out.consts, source.consts);
        for (i, &tag) in source.tags.iter().enumerate() {
            assert_eq!(out.tags[base + i], tag);
            assert_eq!(out.anchor(u32_of(base + i)), source.anchor(u32_of(i)));
            if tag == Tag::Prim {
                let old = source.record(source.data[i][1]);
                let new = out.record(out.data[base + i][1]);
                assert_eq!(new[0], old[0] + u32_of(base));
                assert_eq!(new[1], old[1]); // constant words keep their pool
            }
        }
    }

    #[test]
    fn region_side_rows_follow_each_copy_without_repeating_other_rows() {
        let (mut source, rows) = chain(4);
        let row = rows[1];
        source.fallback.push([row, 0]);
        source.held_args.push((row, rows[0]));
        source
            .inlined
            .borrowed
            .push((hd_base::LocalId::from_raw(0), row));
        let index = Regions::new(&source);
        let topo = Topology::new(&source);
        let mut out = source.clone();
        assert_eq!(index.side_cost(row), 3);
        let base = u32_of(out.len());
        index.append(&source, &topo, &rows, &mut out).unwrap();
        assert_eq!(out.fallback.last(), Some(&[base + row, 0]));
        assert_eq!(out.held_args.last(), Some(&(base + row, base + rows[0])));
        assert_eq!(out.inlined.borrowed.last().unwrap().1, base + row);
        let n = out.fallback.len();
        index.append(&source, &topo, &[rows[0]], &mut out).unwrap();
        assert_eq!(out.fallback.len(), n);
    }

    #[test]
    fn region_rejects_duplicate_rows_bad_rows_and_owned_sources() {
        let (source, rows) = chain(2);
        let topo = Topology::new(&source);
        let index = Regions::new(&source);
        for bad in [vec![rows[0], rows[0]], vec![u32_of(source.len())]] {
            let mut out = source.clone();
            assert!(index.append(&source, &topo, &bad, &mut out).is_err());
            assert_eq!(out, source);
        }
        let mut owned = source.clone();
        owned.phase = Phase::Elaborated;
        assert!(
            Regions::new(&owned)
                .append(&owned, &topo, &rows, &mut source.clone())
                .is_err()
        );
    }

    #[test]
    fn region_private_labels_are_fresh_and_outer_exits_keep_their_target() {
        let mut b = TirBuilder::new(DefId::from_raw(42), BodyKind::Fn);
        let root = b.open_block();
        let outer = b.open_loop();
        let outer_body = b.open_block();
        let inner = b.open_loop();
        let inner_body = b.open_block();
        let leave = b.emit(Tag::Break, outer.0.raw(), NONE, Ty::NEVER, NodeIdx::NONE);
        let inner_body = b.close_block(inner_body, None, Ty::VOID, NodeIdx::NONE);
        b.close_loop(inner, inner_body, Ty::VOID, NodeIdx::NONE);
        let outer_body = b.close_block(outer_body, None, Ty::VOID, NodeIdx::NONE);
        b.close_loop(outer, outer_body, Ty::VOID, NodeIdx::NONE);
        let root = b.close_block(root, None, Ty::VOID, NodeIdx::NONE);
        let source = b.finish(root, &[]).expect("nested loops");
        let topo = Topology::new(&source);
        let index = Regions::new(&source);
        let rows: Vec<_> = (0..source.len()).map(u32_of).collect();
        let mut out = source.clone();
        let base = out.len();
        index.append(&source, &topo, &rows, &mut out).unwrap();
        let new_label = out.data[base + leave.0 as usize][0];
        assert_ne!(new_label, outer.0.raw());
        assert_eq!(
            out.label_inst[new_label as usize],
            source.label_inst[outer.0.raw() as usize] + u32_of(base)
        );
        let at = out.len();
        index.append(&source, &topo, &[leave.0], &mut out).unwrap();
        assert_eq!(out.data[at][0], outer.0.raw());
    }

    #[test]
    fn region_work_is_linear_in_copied_volume_not_unselected_rows() {
        let mut previous = None;
        for width in [100, 1000] {
            let (source, rows) = chain(width);
            let topo = Topology::new(&source);
            let index = Regions::new(&source);
            let mut out = source.clone();
            WORK.with(|w| w.set(0));
            for _ in 0..4 {
                index.append(&source, &topo, &rows, &mut out).unwrap();
            }
            let work = WORK.with(std::cell::Cell::get);
            let volume = out.len() - source.len() + out.extra.len() - source.extra.len();
            assert!(work >= rows.len() * 4);
            assert!(work <= 12 * volume, "{work} for {volume} copied words");
            if let Some(old) = previous {
                assert!(work <= old * 10);
            }
            previous = Some(work);
            WORK.with(|w| w.set(0));
            index.append(&source, &topo, &[rows[0]], &mut out).unwrap();
            assert_eq!(WORK.with(std::cell::Cell::get), 1);
        }
    }
}
