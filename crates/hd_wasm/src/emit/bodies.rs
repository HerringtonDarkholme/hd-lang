//! A link's distinct bodies, numbered.

use hd_base::{HashMap, InstId};
use hd_tir::ir::Body;

/// Number live bodies once in first-use order. Only this constructor
/// compares addresses. Unit keys, loans and the emitter's request use dense indices.
pub(crate) struct BodyGroups<'a> {
    pub(crate) distinct: Vec<&'a Body>,
    number: Vec<usize>,
}

impl<'a> BodyGroups<'a> {
    pub(crate) fn new(
        len: usize,
        order: &[InstId],
        body: impl Fn(InstId) -> Option<&'a Body>,
    ) -> Self {
        let mut at = HashMap::default();
        at.reserve(order.len());
        let mut distinct = Vec::new();
        let mut number = vec![usize::MAX; len];
        for &id in order {
            if let Some(b) = body(id) {
                number[id.idx()] = *at.entry(std::ptr::from_ref(b)).or_insert_with(|| {
                    distinct.push(b);
                    distinct.len() - 1
                });
            }
        }
        Self { distinct, number }
    }

    pub(crate) fn index(&self, id: InstId) -> Option<usize> {
        self.number
            .get(id.idx())
            .copied()
            .filter(|&i| i != usize::MAX)
    }
}

#[test]
fn numbering_reads_each_instance_once_even_with_shared_and_missing_bodies() {
    use hd_tir::ir::BodyKind;
    for depth in [7, 28] {
        let bodies: Vec<_> = (0..depth)
            .map(|i| Body::new(hd_base::DefId::from_raw(i), BodyKind::Fn))
            .collect();
        let ids: Vec<_> = (0..3 * depth).map(InstId::from_raw).collect();
        let reads = std::cell::Cell::new(0);
        let groups = BodyGroups::new(ids.len(), &ids, |id| {
            reads.set(reads.get() + 1);
            (id.idx() % 3 != 2).then(|| &bodies[id.idx() / 3])
        });
        assert_eq!(groups.distinct.len(), bodies.len());
        for &id in &ids {
            assert_eq!(
                groups.index(id),
                (id.idx() % 3 != 2).then_some(id.idx() / 3)
            );
        }
        assert_eq!(reads.get(), ids.len());
    }
}
