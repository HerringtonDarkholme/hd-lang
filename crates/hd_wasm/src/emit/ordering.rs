//! Fold tests of a primitive three-way comparison into relations, as LLVM's
//! `InstCombineCompares::foldICmpSelectConstant` does. The census proves the
//! comparison never escapes to a value consumer. Compute relations at the
//! original call, preserving borrowed operand snapshots and evaluation order.
//! A single queried variant is one bool; several use two bits (less, equal),
//! with greater represented by zero. Both fit the original scalar slot, so
//! suspension spills and restores the same storage without extra live values.

use hd_base::{HashMap, StageResult};
use hd_mono::{Target, TargetKind};
use hd_tir::ir::{Body, IntrinsicOp, PrimOp, Ref, Tag, TagMap};
use hd_types::Ty;

use super::Em;
use crate::op::Op as I;

impl Em<'_, '_, '_> {
    /// Follow forwarding blocks and joins before classifying the observers.
    /// cost: O((instructions + operands) alpha(instructions)), with iterative
    /// union/find as in LLVM ADT `EquivalenceClasses`, and no flow fixpoint.
    pub(super) fn ordering_queries(&self, calls: &[u32]) -> HashMap<u32, u8> {
        let comparisons: hd_base::HashSet<u32> = calls
            .iter()
            .filter_map(|&i| {
                crate::work::use_facts(1);
                let Target::Call(call) = self.calls.get(&i)? else {
                    return None;
                };
                if !matches!(
                    call.kind,
                    TargetKind::Builtin {
                        op: Some(hd_base::BuiltinOp::Cmp),
                        ..
                    }
                ) {
                    return None;
                }
                let ty = self.ty(i);
                if self.cx().tracked(ty) || crate::layout::holds_drop(self.pool(), self.env(), ty) {
                    // Cleanup may observe a variant even when its ordinary
                    // consumers only test it. Keep that representation.
                    return None;
                }
                Some(i)
            })
            .collect();
        if comparisons.is_empty() {
            return HashMap::default();
        }
        // Compact this sub-body only: allocating for all of a closure's
        // enclosing body at each emitted closure would be quadratic.
        let index: HashMap<u32, usize> =
            self.rows.iter().enumerate().map(|(j, &i)| (i, j)).collect();
        let mut sets = Sets::new(self.rows.len());
        for &i in self.rows.iter() {
            crate::work::use_facts(1);
            let at = i as usize;
            let [a, b] = self.b.data[at];
            match self.b.tags[at] {
                Tag::Block => link(self.b, &index, &mut sets, i, b),
                Tag::Break => {
                    if let Some(&to) = self.b.label_inst.get(a as usize) {
                        link(self.b, &index, &mut sets, to, b);
                    }
                }
                Tag::Scope | Tag::Guard => link(self.b, &index, &mut sets, i, a),
                Tag::If => {
                    for &v in self.b.record(b) {
                        link(self.b, &index, &mut sets, i, v);
                    }
                }
                Tag::Match => {
                    // The first block is the decision tree, not an arm.
                    for &v in self.b.record(b).iter().skip(1) {
                        link(self.b, &index, &mut sets, i, v);
                    }
                }
                Tag::SwitchTag | Tag::SwitchInt => {
                    // Generated switches can produce a value directly.
                    let cases = self.b.record(b);
                    for pair in cases[..cases.len().saturating_sub(1)].as_chunks::<2>().0 {
                        link(self.b, &index, &mut sets, i, pair[1]);
                    }
                    if let Some(&other) = cases.last() {
                        link(self.b, &index, &mut sets, i, other);
                    }
                }
                Tag::Loop | Tag::With => link(self.b, &index, &mut sets, i, b),
                Tag::Coerce if self.b.same_value_coercion(at) => {
                    link(self.b, &index, &mut sets, i, a);
                }
                _ => continue,
            }
            crate::work::use_facts(1); // One forwarding owner classified.
        }
        let roots: Vec<_> = (0..self.rows.len()).map(|i| sets.find(i)).collect();
        let mut has_comparison = vec![false; roots.len()];
        let mut blocked = sets.blocked;
        let mut masks = vec![0u8; roots.len()];
        let mut operands = Vec::new();
        for (j, &i) in self.rows.iter().enumerate() {
            crate::work::use_facts(1);
            let at = i as usize;
            let [a, b] = self.b.data[at];
            let tag = self.b.tags[at];
            let root = roots[j];
            if comparisons.contains(&i) {
                has_comparison[root] = true;
            } else if !(matches!(
                tag,
                Tag::Block
                    | Tag::Scope
                    | Tag::Guard
                    | Tag::If
                    | Tag::Loop
                    | Tag::With
                    | Tag::Match
                    | Tag::SwitchTag
                    | Tag::SwitchInt
            ) || (tag == Tag::Coerce && self.b.same_value_coercion(at)))
            {
                // A value from an opaque call, parameter, constructor or
                // local cannot use the captured-relation representation.
                blocked[root] = true;
            }
            hd_tir::own::operands(self.b, at, &mut operands);
            for operand in &operands {
                crate::work::use_facts(1);
                if operand.role == hd_tir::ir::Role::Dropped {
                    continue;
                }
                let Some(&source) = index.get(&operand.value) else {
                    continue;
                };
                let source = roots[source];
                match tag {
                    Tag::Match | Tag::SwitchTag if a == operand.value => {
                        if tag == Tag::SwitchTag {
                            let cases = self.b.record(b);
                            for pair in cases[..cases.len().saturating_sub(1)].as_chunks::<2>().0 {
                                crate::work::use_facts(1);
                                if pair[0] < 3 {
                                    masks[source] |= 1 << pair[0];
                                } else {
                                    blocked[source] = true;
                                }
                            }
                        }
                    }
                    Tag::Intrinsic if IntrinsicOp::from_u32(a) == Some(IntrinsicOp::TagMap) => {
                        let relation = TagMap::preview(self.b, b).and_then(|(s, plan)| {
                            let TagMap::Two { test, .. } = plan else {
                                return None;
                            };
                            (s == operand.value)
                                .then(|| super::match_value::ordering_relation(&test))
                                .flatten()
                        });
                        if let Some((variant, _)) = relation {
                            masks[source] |= 1 << variant;
                        } else {
                            blocked[source] = true;
                        }
                    }
                    Tag::Block if b == operand.value && root == source => {}
                    Tag::Coerce
                        if a == operand.value
                            && root == source
                            && self.b.same_value_coercion(at) => {}
                    Tag::Break if b == operand.value => {
                        let target = self
                            .b
                            .label_inst
                            .get(a as usize)
                            .and_then(|id| index.get(id));
                        if target.is_none_or(|&to| roots[to] != source) {
                            blocked[source] = true;
                        }
                    }
                    _ => blocked[source] = true,
                }
            }
        }
        self.rows
            .iter()
            .enumerate()
            .filter_map(|(j, &value)| {
                let root = roots[j];
                (has_comparison[root] && !blocked[root] && masks[root] != 0)
                    .then_some((value, masks[root]))
            })
            .collect()
    }

    /// Capture only the relations the decision needs, at the builtin call.
    pub(super) fn queried_ordering(&mut self, i: u32, args: &[u32]) -> StageResult<bool> {
        let Some(&mask) = self.ordering_queries.get(&i) else {
            return Ok(false);
        };
        if mask.is_power_of_two() {
            let op = match mask {
                1 => PrimOp::Lt,
                2 => PrimOp::Eq,
                _ => PrimOp::Gt,
            };
            self.prim_value(op, args, Ty::BOOL)?;
        } else {
            self.prim_value(PrimOp::Lt, args, Ty::BOOL)?;
            self.prim_value(PrimOp::Eq, args, Ty::BOOL)?;
            self.f.i32(1);
            self.f.op(I::I32Shl);
            self.f.op(I::I32Or);
        }
        self.store(i)?;
        Ok(true)
    }

    pub(super) fn ordering_test(&mut self, value: u32, variant: u32) -> StageResult<bool> {
        let Some(&mask) = self.ordering_queries.get(&value) else {
            return Ok(false);
        };
        self.comp(value, 0)?;
        if mask.is_power_of_two() {
            // ruled out: the census records every explicit SwitchTag case;
            // no other consumer may observe this alternate representation.
            assert!(variant < 3 && mask == 1 << variant);
        } else {
            match variant {
                0 | 1 => {
                    self.f.i32(1 << variant);
                    self.f.op(I::I32And);
                }
                _ => self.f.op(I::I32Eqz),
            }
        }
        Ok(true)
    }
}

/// A compact equivalence index with path compression and union by size.
/// Both walks are iterative; each class contains at most the sub-body's
/// instruction count, so union sizes cannot exceed the allocated rows.
struct Sets {
    parent: Vec<usize>,
    size: Vec<usize>,
    blocked: Vec<bool>,
}

impl Sets {
    fn new(n: usize) -> Self {
        Self {
            parent: (0..n).collect(),
            size: vec![1; n],
            blocked: vec![false; n],
        }
    }
    fn find(&mut self, mut i: usize) -> usize {
        let start = i;
        while self.parent[i] != i {
            crate::work::use_facts(1);
            i = self.parent[i];
        }
        let root = i;
        i = start;
        while self.parent[i] != i {
            crate::work::use_facts(1);
            let next = self.parent[i];
            self.parent[i] = root;
            i = next;
        }
        root
    }
    fn union(&mut self, a: usize, b: usize) {
        let (mut a, mut b) = (self.find(a), self.find(b));
        if a == b {
            return;
        }
        if self.size[a] < self.size[b] {
            std::mem::swap(&mut a, &mut b);
        }
        self.parent[b] = a;
        self.size[a] += self.size[b];
        self.blocked[a] |= self.blocked[b];
    }

    fn reject(&mut self, row: usize) {
        let root = self.find(row);
        self.blocked[root] = true;
    }
}

fn link(b: &Body, index: &HashMap<u32, usize>, sets: &mut Sets, to: u32, from: u32) {
    let Some(&to_row) = index.get(&to) else {
        return;
    };
    if from == hd_tir::ir::NONE {
        return;
    }
    let Some(from) = Ref(from).as_inst() else {
        // A constant is a real incoming value too; it still has the
        // ordinary tag representation, so the whole join must keep it.
        sets.reject(to_row);
        return;
    };
    let Some(&from_row) = index.get(&from.0) else {
        sets.reject(to_row);
        return;
    };
    if b.ty[to as usize] == b.ty[from.0 as usize] {
        sets.union(to_row, from_row);
    } else if b.ty[from.0 as usize] != Ty::NEVER {
        sets.reject(to_row);
    }
}
