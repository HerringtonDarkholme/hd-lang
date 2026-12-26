//! A link's distinct bodies, numbered.

use hd_base::{HashMap, InstId};

/// Number live bodies once in first-use order. Only this constructor
/// compares addresses. Unit keys, loans and the emitter's request use dense indices.
pub(crate) struct BodyGroups<'a, B = hd_tir::Body> {
    pub(crate) distinct: Vec<&'a B>,
    number: Vec<usize>,
}

impl<'a, B> BodyGroups<'a, B> {
    pub(crate) fn new(
        len: usize,
        order: &[InstId],
        body: impl Fn(InstId) -> Option<&'a B>,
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
    for depth in [7u32, 28] {
        let bodies: Vec<_> = (0..depth).collect();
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
