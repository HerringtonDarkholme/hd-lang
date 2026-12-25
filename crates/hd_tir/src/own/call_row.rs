//! A call's temporary context owns its row's provider data.
//! The copy packet and the temporary context's last use are separate
//! statements. An empty concrete row or a forwarded open context lowers
//! neither; a cold suspension constructor keeps its own row count.
//! A final scoped provider may supply an entry's existing owner. Its
//! conditional Release/Operand permission leaves the ordinary Drop intact
//! unless lowering selects that exact provider for that exact final call.

use crate::ir::{Body, NONE, Ref, Root, Tag, Topology, u32_of};

/// Final scoped owners that a tail function-value context may take.
/// One operand census and a bottom-up tail summary are linear in body size.
/// No path joins, retry or input-depth native recursion are needed.
pub(super) fn transfers(b: &Body, topo: &Topology) -> Vec<(u32, u32, u32)> {
    transfer_facts(b, topo, || {})
}

fn transfer_facts(b: &Body, topo: &Topology, mut visit: impl FnMut()) -> Vec<(u32, u32, u32)> {
    if !b.tags.contains(&Tag::With) {
        return Vec::new();
    }
    let mut preceding = vec![NONE; b.len()];
    for (i, tag) in b.tags.iter().enumerate() {
        visit();
        if *tag != Tag::Block {
            continue;
        }
        let mut last = NONE;
        for &member in b.record(b.data[i][0]) {
            visit();
            preceding[member as usize] = last;
            if !matches!(b.tags[member as usize], Tag::Drop | Tag::LoanEnd)
                && !crate::ir::count::boundary(b, member as usize)
            {
                last = member;
            }
        }
    }
    let mut uses = vec![0usize; b.len()];
    let mut drops = vec![NONE; b.len()];
    let mut ops = Vec::new();
    let mut tails = vec![NONE; b.len()];
    for i in 0..b.len() {
        visit();
        if b.tags[i] == Tag::Drop {
            let place = b.view(b.data[i][0]);
            if place.whole()
                && let Root::Value(value) = place.root
            {
                let slot = &mut drops[value as usize];
                // Multiple cleanup paths cannot share a conditional transfer.
                if *slot == NONE {
                    *slot = u32_of(i);
                } else {
                    uses[value as usize] += 2;
                }
            } else {
                super::operands(b, i, &mut ops);
                for op in &ops {
                    visit();
                    uses[op.value as usize] += 1;
                }
            }
        } else {
            super::operands(b, i, &mut ops);
            for op in &ops {
                visit();
                uses[op.value as usize] += 1;
            }
        }
        tails[i] = match b.tags[i] {
            Tag::CallValue => u32_of(i),
            Tag::Block => {
                let tail = b.data[i][1];
                if let Some(tail) = Ref(tail).as_inst() {
                    let tail = tail.0 as usize;
                    let last = b
                        .record(b.data[i][0])
                        .iter()
                        .rev()
                        .inspect(|_| visit())
                        .find(|&&v| !crate::ir::count::boundary(b, v as usize));
                    if last == Some(&u32_of(tail)) {
                        tails[tail]
                    } else {
                        NONE
                    }
                } else {
                    NONE
                }
            }
            Tag::Scope if b.record(b.data[i][1]).is_empty() => tails[b.data[i][0] as usize],
            Tag::With => tails[b.data[i][1] as usize],
            _ => NONE,
        };
    }
    let mut out = Vec::new();
    for (i, &tail) in tails.iter().enumerate() {
        visit();
        if b.tags[i] != Tag::With || tail == NONE {
            continue;
        }
        for (operand, pair) in b.record(b.data[i][0]).as_chunks::<2>().0.iter().enumerate() {
            visit();
            let Some(value) = Ref(pair[1]).as_inst() else {
                continue;
            };
            let value = value.0 as usize;
            let drop = drops[value];
            if uses[value] != 1
                || drop == NONE
                || topo.blk[drop as usize] != topo.blk[i]
                || topo.pos[drop as usize] <= topo.pos[i]
            {
                continue;
            }
            if preceding[drop as usize] == u32_of(i) {
                out.push((u32_of(i), u32_of(operand), tail));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::ir::{BodyKind, TirBuilder, Topology};

    use hd_base::{DefId, NodeIdx};
    use hd_types::Ty;

    fn scoped(width: usize, depth: usize, shared: bool, later: bool, cleanup: bool) -> Body {
        let n = NodeIdx::NONE;
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let outer = b.open_block();
        let mut values = Vec::new();
        for _ in 0..if shared { 1 } else { width } {
            let empty = b.words_record(&[]);
            values.push(b.emit(Tag::NewStruct, NONE, empty, Ty(43), n));
        }
        let pairs = b.words_record(
            &(0..width)
                .flat_map(|k| [Ty(43).0, values[if shared { 0 } else { k }].0])
                .collect::<Vec<_>>(),
        );
        let inner = b.open_block();
        let mut layers = Vec::new();
        for _ in 0..depth {
            layers.push(b.open_block());
        }
        let callback = b.const_value(Ty(45), 0);
        let args = b.call_args_record(&[], crate::ir::Providers::None);
        let mut tail = b.emit(Tag::CallValue, callback.0, args, Ty::I32, n);
        while let Some(layer) = layers.pop() {
            let block = b.close_block(layer, Some(tail), Ty::I32, n);
            let suites = if cleanup {
                let suite = b.open_block();
                let suite = b.close_block(suite, None, Ty::VOID, n);
                b.words_record(&[suite.0])
            } else {
                b.words_record(&[])
            };
            tail = b.emit(Tag::Scope, block.0, suites, Ty::I32, n);
        }
        let block = b.close_block(inner, Some(tail), Ty::I32, n);
        let scope = b.emit(Tag::With, pairs, block.0, Ty::I32, n);
        if later {
            let args = b.call_args_record(&[], crate::ir::Providers::None);
            b.emit(Tag::CallValue, callback.0, args, Ty::I32, n);
        }
        for value in values {
            let place = b.place(&crate::ir::Place {
                root: crate::ir::PlaceRoot::Value(value),
                proj: Vec::new(),
            });
            b.emit(Tag::Drop, place, NONE, Ty::VOID, n);
        }
        let root = b.close_block(outer, Some(scope), Ty::I32, n);
        b.finish_tolerating(root, &[], &[22]).unwrap()
    }

    #[test]
    fn scoped_owner_proof_counts_linear_work_at_width_1000_and_depth_20() {
        for (width, depth) in [(1, 0), (1000, 0), (1, 20), (1000, 20)] {
            let b = scoped(width, depth, false, false, false);
            let mut work = 0;
            let facts = transfer_facts(&b, &Topology::new(&b), || work += 1);
            assert_eq!(facts.len(), width);
            assert!(
                work <= 12 * b.len(),
                "{width} x {depth}: {work} visits for {} rows",
                b.len()
            );
        }
    }

    #[test]
    fn shared_provider_values_later_work_and_cleanup_keep_their_old_owner() {
        for b in [
            scoped(2, 0, true, false, false),
            scoped(1, 0, false, true, false),
            scoped(1, 1, false, false, true),
        ] {
            assert_eq!(transfers(&b, &Topology::new(&b)), []);
        }
    }
}
