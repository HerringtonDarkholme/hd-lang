//! Each local's stores ([`Body::stored_local`]), built once per body for
//! every pass that asks which values a local holds.

use super::{Body, NONE, csr, u32_of};

/// Each local's `Store`s into all or part of it, in instruction order:
/// compressed rows of (store, stored value), the value `NONE` for a store
/// into a part. `stores[l]` is local `l`'s row. One pass over the body and
/// a counting sort: O(instructions + locals + distinct place projection words).
#[derive(Debug, Default)]
pub struct LocalStores {
    at: Vec<u32>,
    rows: Vec<(u32, u32)>,
}

impl LocalStores {
    #[must_use]
    pub fn new(b: &Body) -> Self {
        let mut places = hd_base::HashMap::default();
        let stores: Vec<(u32, u32, u32)> = (0..b.len())
            .filter_map(|i| {
                work!(1);
                if b.tags[i] != super::Tag::Store {
                    return None;
                }
                let word = b.data[i][0];
                let (l, whole) = if word & super::place::BARE_LOCAL != 0 {
                    b.stored_local(i)
                } else {
                    *places.entry(word).or_insert_with(|| {
                        work!({
                            let view = b.view(word);
                            (view.to - view.from) as usize
                        });
                        b.stored_local(i)
                    })
                }?;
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

#[cfg(test)]
mod tests {
    use super::super::{Place, PlaceRoot, Proj, local_flags};
    use super::*;
    use crate::{BodyKind, Tag, TirBuilder};
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_types::Ty;

    #[test]
    fn shared_deep_store_places_have_linear_counted_census_work() -> Result<(), String> {
        for indirect in [false, true] {
            for depth in [20, 1000] {
                let mut counts = Vec::new();
                for n in [250, 1000] {
                    let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
                    let block = b.open_block();
                    let local = b.local(Ty(9001), Symbol::NONE, local_flags::PARAM, NodeIdx::NONE);
                    let mut proj = vec![Proj::Field(0); depth];
                    if indirect {
                        proj.push(Proj::Deref);
                    }
                    let place_word = b.place(&Place {
                        root: PlaceRoot::Local(local),
                        proj,
                    });
                    let zero = b.const_value(Ty::I32, 0);
                    for _ in 0..n {
                        b.emit(Tag::Store, place_word, zero.0, Ty::VOID, NodeIdx::NONE);
                    }
                    let block = b.close_block(block, None, Ty::VOID, NodeIdx::NONE);
                    let body = b
                        .finish_tolerating(block, &[], &[22])
                        .map_err(|e| format!("{e:?}"))?;
                    crate::measurements::reset();
                    let stores = LocalStores::new(&body);
                    let work = crate::measurements::total();
                    assert_eq!(
                        stores[local.raw() as usize].len(),
                        if indirect { 0 } else { n }
                    );
                    assert!(
                        work <= body.len() + depth + 1,
                        "{indirect}/{depth}/{n}: {work}"
                    );
                    eprintln!(
                        "local-store census: indirect={indirect}, queries={n}, depth={depth}, work={work}"
                    );
                    counts.push(work);
                }
                assert!(counts[1] <= 4 * counts[0] + 64, "{counts:?}");
            }
        }
        Ok(())
    }
}
