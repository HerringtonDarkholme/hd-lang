//! A `ListFill` stores one consumed value `count` times. The list then
//! holds `count` copies of a value that came in with one count, so the
//! operation's count statement gives it the other `count - 1`, which a
//! backend writes as one copy per later slot, as Rust's `vec![x; n]`
//! clones `n - 1` times, or as one addition; at a `count` of 0 the same
//! statement ends the value. A value with no counted leaf needs none.

use super::OwnCx;
use crate::ir::{
    Body, IntrinsicOp, Tag,
    count::{At, Info, Part},
    u32_of,
};
use hd_types::Ty;

/// The value operand's position in a `ListFill` record.
pub(crate) const VALUE: u32 = 1;

pub(super) fn counts(b: &Body, cx: &dyn OwnCx, i: usize, out: &mut Vec<(Tag, u32, Info)>) {
    if b.tags[i] != Tag::Intrinsic
        || IntrinsicOp::from_u32(b.data[i][0]) != Some(IntrinsicOp::ListFill)
    {
        return;
    }
    let value = b.record(b.data[i][1]).get(VALUE as usize).copied();
    let ty = value.and_then(|v| b.value_ty(v)).unwrap_or(Ty::POISON);
    if cx.counted(ty) {
        out.push((
            Tag::Retain,
            u32_of(i),
            Info::new(At::Operation, Part::Operand(VALUE), 0),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{BodyKind, TirBuilder, Topology, count};
    use crate::own::tests::Cx;
    use hd_base::{DefId, NodeIdx};

    struct Facts;
    crate::own::test_cx::own_cx!(
        Facts,
        [
            temporary_owner_name,
            pass,
            pass_value,
            may_write,
            parts,
            holds_coll
        ],
        lent = [received],
        {
            fn counted(&self, ty: Ty) -> bool {
                matches!(ty, Ty(43 | 45 | 47)) || Cx.counted(ty)
            }
        }
    );

    /// `ListFill [list, value, count]` of a constant `value` of type `ty`.
    fn body(ty: Ty) -> Body {
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let block = b.open_block();
        let list = b.const_value(Ty(44), 0);
        let value = b.const_value(ty, 0);
        let count = b.const_value(Ty::I32, 3);
        let args = b.refs_record(&[list, value, count]);
        let fill = b.emit(
            Tag::Intrinsic,
            IntrinsicOp::ListFill as u32,
            args,
            Ty::VOID,
            NodeIdx::NONE,
        );
        let root = b.close_block(block, Some(fill), Ty::VOID, NodeIdx::NONE);
        b.finish(root, &[]).unwrap()
    }

    #[test]
    fn a_fill_states_one_retain_of_its_value_only_when_counted() {
        for ty in [Ty(43), Ty(45), Ty(47), Ty::I32, Ty::BOOL] {
            let mut b = body(ty);
            b.anchors = vec![29; b.len()];
            for _ in 0..2 {
                crate::own::tests::state(&mut b, &Facts);
                let target = u32_of(b.tags.iter().position(|&t| t == Tag::Intrinsic).unwrap());
                let topo = Topology::new(&b);
                let rows: Vec<_> = (0..b.len())
                    .filter(|&i| Info::read(&b, i).is_some_and(|c| c.at == At::Operation))
                    .collect();
                assert_eq!(rows.len(), usize::from(Facts.counted(ty)), "{ty:?}");
                assert_eq!(
                    count::operation(&b, &topo, target, Tag::Retain, Part::Operand(VALUE)),
                    Facts
                        .counted(ty)
                        .then_some(Info::new(At::Operation, Part::Operand(VALUE), 0))
                );
                for i in rows {
                    assert_eq!(b.data[i][0], target);
                    assert_eq!(b.anchors[i], b.anchors[target as usize]);
                    assert!(count::adjacent(&b, &topo, target, u32_of(i)));
                }
            }
        }
    }

    #[test]
    fn a_fills_retain_needs_its_complete_contract() {
        let mut b = body(Ty(43));
        crate::own::tests::state(&mut b, &Facts);
        let i = (0..b.len())
            .find(|&i| Info::read(&b, i).is_some_and(|c| c.at == At::Operation))
            .unwrap();
        let infos = [
            Info::new(At::Cold, Part::Operand(VALUE), 0),
            Info::new(At::Operation, Part::Row, 0),
            Info::new(At::Operation, Part::Operand(0), 0),
            Info::new(At::Operation, Part::Operand(2), 0),
            Info::new(At::Operation, Part::Operand(VALUE), 2),
        ];
        crate::own::tests::assert_contract_enforced(&b, i, &infos, &Facts);
    }
}
