//! Each local's stores ([`Body::stored_local`]), built once per body for
//! every pass that asks which values a local holds.

use super::{Body, NONE, csr, u32_of};

/// Each local's `Store`s into all or part of it, in instruction order:
/// compressed rows of (store, stored value), the value `NONE` for a store
/// into a part. `stores[l]` is local `l`'s row. One pass over the body and
/// a counting sort: O(instructions + locals).
#[derive(Debug, Default)]
pub struct LocalStores {
    at: Vec<u32>,
    rows: Vec<(u32, u32)>,
}

impl LocalStores {
    #[must_use]
    pub fn new(b: &Body) -> Self {
        let stores: Vec<(u32, u32, u32)> = (0..b.len())
            .filter_map(|i| {
                let (l, whole) = b.stored_local(i)?;
                Some((l.raw(), u32_of(i), if whole { b.data[i][1] } else { NONE }))
            })
            .collect();
        let rows = stores.iter().enumerate().map(|(k, s)| (s.0, u32_of(k)));
        let (at, order) = csr(b.local_ty.len(), rows);
        let rows = order
            .iter()
            .map(|&k| (stores[k as usize].1, stores[k as usize].2));
        Self {
            at,
            rows: rows.collect(),
        }
    }

    /// The value of local `l`'s one store, when it stores all of `l`.
    #[must_use]
    pub fn unique(&self, l: usize) -> Option<u32> {
        match self[l] {
            [(_, value)] if value != NONE => Some(value),
            _ => None,
        }
    }
}

impl std::ops::Index<usize> for LocalStores {
    type Output = [(u32, u32)];

    /// Local `l`'s stores; none for a local the body does not have.
    fn index(&self, l: usize) -> &Self::Output {
        match (self.at.get(l), self.at.get(l + 1)) {
            (Some(&from), Some(&to)) => &self.rows[from as usize..to as usize],
            _ => &[],
        }
    }
}
