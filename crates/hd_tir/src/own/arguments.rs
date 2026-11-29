//! A function-value call can transfer native argument components while
//! retaining their borrowed reference-count carrier at the call site.
//! One release packet names that carrier; Copy inputs borrow instead.

use super::OwnCx;
use crate::ir::{
    Body, Ref, Tag,
    count::{At, Info, Part},
    u32_of,
};

pub(super) fn counts(b: &Body, cx: &dyn OwnCx) -> Vec<(Tag, u32, Info)> {
    let mut out = Vec::new();
    for (i, &tag) in b.tags.iter().enumerate() {
        if tag != Tag::CallValue {
            continue;
        }
        let callee = Ref(b.data[i][0]);
        let ty = match callee.as_inst() {
            Some(v) => b.ty[v.0 as usize],
            None => b.consts[(callee.0 & !Ref::CONST_BIT) as usize].0,
        };
        let n = b.call_args(i).len();
        if (0..n).any(|k| {
            cx.pass_value(ty, k, n) == super::Pass::Owned && cx.function_lends_counts(ty, k, n)
        }) {
            // An owning argument can retain a carrier of borrowed reference
            // counts after its native components transfer to the callback.
            out.push((
                Tag::Release,
                u32_of(i),
                Info::new(At::Operation, Part::Arguments, 2),
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{
        BodyKind, ReadMode, TirBuilder, TirSink, Topology, count, local_flags, verify_owned,
    };
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_types::Ty;

    struct Facts;
    crate::own::test_cx::own_cx!(
        Facts,
        [
            temporary_owner_name,
            counted,
            pass,
            may_write,
            parts,
            received,
            holds_coll
        ],
        {
            fn pass_value(&self, ty: Ty, _: usize, _: usize) -> super::super::Pass {
                if matches!(ty, Ty(43..=45)) {
                    super::super::Pass::Owned
                } else {
                    super::super::Pass::Lent
                }
            }
            fn function_lends_counts(&self, ty: Ty, _: usize, _: usize) -> bool {
                matches!(ty, Ty(43 | 45 | 46))
            }
            fn function_has_requirement_row(&self, ty: Ty) -> bool {
                ty == Ty(45)
            }
        }
    );

    fn body(ty: Ty, constant: bool, n: usize) -> Body {
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let block = b.open_block();
        let callee = if constant {
            b.const_value(ty, 0)
        } else {
            let l = b.local(ty, Symbol::from_raw(0), local_flags::PARAM, NodeIdx::NONE);
            b.get(l, ty, NodeIdx::NONE)
        };
        let arg = b.const_value(Ty::I32, 0);
        let args = b.call_args_record(&vec![arg; n], crate::ir::Providers::None);
        b.emit(Tag::CallValue, callee.0, args, Ty::I32, NodeIdx::NONE);
        let root = b.close_block(block, None, Ty::VOID, NodeIdx::NONE);
        let mut b = b.finish(root, &[]).unwrap();
        for (i, &tag) in b.tags.iter().enumerate() {
            if tag == Tag::Read {
                b.data[i][1] = ReadMode::Borrow as u32;
            }
        }
        b
    }

    fn state(b: &mut Body) {
        crate::own::tests::state(b, &Facts);
    }

    #[test]
    fn a_native_transfer_states_one_release_for_its_borrowed_count_carrier() {
        for ty in [Ty(43), Ty(44), Ty(45), Ty(46)] {
            for constant in [false, true] {
                for n in 0..3 {
                    let mut b = body(ty, constant, n);
                    b.anchors = vec![37; b.len()];
                    for _ in 0..2 {
                        state(&mut b);
                        let ds: Vec<_> = (0..b.len())
                            .filter(|&i| {
                                Info::read(&b, i).is_some_and(|c| c.part == Part::Arguments)
                            })
                            .collect();
                        assert_eq!(ds.len(), usize::from(n > 0 && matches!(ty, Ty(43 | 45))));
                        for i in ds {
                            let target = b.data[i][0];
                            assert_eq!(b.tags[i], Tag::Release);
                            assert_eq!(b.tags[target as usize], Tag::CallValue);
                            assert_eq!(
                                Info::read(&b, i),
                                Some(Info::new(At::Operation, Part::Arguments, 2))
                            );
                            assert!(count::adjacent(&b, &Topology::new(&b), target, u32_of(i)));
                            assert_eq!(b.anchors[i], b.anchors[target as usize]);
                        }
                    }
                    let text = crate::ir::print(&b);
                    assert_eq!(crate::ir::print(&crate::ir::parse(&text).unwrap()), text);
                }
            }
        }
    }

    #[test]
    fn a_spread_and_its_row_keep_independent_action_and_part_readers() {
        let mut b = body(Ty(45), false, 1);
        state(&mut b);
        let target = u32_of(b.tags.iter().position(|&t| t == Tag::CallValue).unwrap());
        let topo = Topology::new(&b);
        for (action, part, reason) in [
            (Tag::Retain, Part::Row, 0),
            (Tag::Release, Part::Row, 2),
            (Tag::Release, Part::Arguments, 2),
        ] {
            assert_eq!(
                count::operation(&b, &topo, target, action, part),
                Some(Info::new(At::Operation, part, reason))
            );
        }
        assert_eq!(
            count::operation(&b, &topo, target, Tag::Retain, Part::Arguments),
            None
        );
    }

    #[test]
    fn a_spread_needs_its_packets_action_part_phase_reason_target_and_position() {
        let mut b = body(Ty(43), false, 1);
        state(&mut b);
        let i = (0..b.len())
            .find(|&i| Info::read(&b, i).is_some_and(|c| c.part == Part::Arguments))
            .unwrap();
        let infos = [
            Info::new(At::Cold, Part::Arguments, 2),
            Info::new(At::Operation, Part::Row, 2),
            Info::new(At::Operation, Part::Arguments, 0),
        ];
        crate::own::tests::assert_contract_enforced(&b, i, &infos, &Facts);
        let mut wrong = b.clone();
        let record = wrong.data[i][1] as usize;
        wrong.extra[record + 3] = 1; // Arguments has no element index.
        assert!(Info::read(&wrong, i).is_none());
        assert!(!verify_owned(&wrong, &Facts).is_empty());
    }
}
