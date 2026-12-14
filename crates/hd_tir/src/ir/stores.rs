//! Each local's stores ([`Body::stored_local`]), built once per body for
//! every pass that asks which values a local holds.

use super::{Body, NONE, Nest, Proj, ReadMode, Root, Tag, Topology, csr, place, u32_of};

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

/// The final store to a field of an unborrowed local, if it executes on the
/// straight-line entry path. An inlined callee's scopes can surround the
/// store while an outer block contains the read. LLVM GVN similarly
/// forwards a dominating store when no intervening write can alias it.
/// Here every borrow disqualifies the local. Any later write to the
/// whole local or this field disqualifies the store, even off the path.
/// Cost: one structured preorder index and two scans. Each projection is
/// examined at most once per scan. No search back from an individual read.
#[derive(Default)]
pub struct FieldStores(hd_base::HashMap<usize, u32>);

impl FieldStores {
    /// The stored value reaching a copy read, if proven.
    #[must_use]
    pub fn reaching(&self, read: usize) -> Option<u32> {
        self.0.get(&read).copied()
    }

    fn candidate(body: &Body) -> bool {
        body.sub_root.len() == 1
            && body.tags.iter().enumerate().any(|(i, tag)| {
                *tag == Tag::Store
                    && body.data[i][0] & place::BARE_LOCAL == 0
                    && matches!(body.view(body.data[i][0]).root, Root::Local(_))
            })
    }

    /// Build the preorder only for bodies with projected stores.
    #[must_use]
    pub fn new(body: &Body) -> Self {
        if !Self::candidate(body) {
            return Self::default();
        }
        let topo = Topology::new(body);
        let nest = Nest::new(body, &topo);
        Self::index(body, &topo, |i| nest.entry(u32_of(i)))
    }

    /// Use the caller's block preorder. An unreachable instruction has entry NONE.
    #[must_use]
    pub fn with_preorder(body: &Body, topo: &Topology, entry: &[u32]) -> Self {
        if !Self::candidate(body) {
            return Self::default();
        }
        Self::index(body, topo, |i| entry[i])
    }

    fn index(body: &Body, topo: &Topology, entry: impl Fn(usize) -> u32) -> Self {
        let stores = LocalStores::new(body);
        let mut values = hd_base::HashMap::default();
        let mut end = NONE;
        let mut whole = vec![0; body.local_ty.len()];
        let mut fields = hd_base::HashMap::default();
        for (i, &tag) in body.tags.iter().enumerate() {
            let at = entry(i);
            if tag == Tag::Block && !topo.is_root[i] {
                let owner = topo.owner[i] as usize;
                if body.tags.get(owner) != Some(&Tag::Scope)
                    || body.data[owner][0] != u32_of(i)
                    || body.data[owner][1] == NONE
                    || !body.record(body.data[owner][1]).is_empty()
                {
                    end = end.min(at);
                }
            }
            if matches!(tag, Tag::Break | Tag::Continue | Tag::Return | Tag::ToArm) {
                end = end.min(at);
            }

            let [word, mode] = body.data[i];
            if !(matches!(tag, Tag::Ref | Tag::Store)
                || tag == Tag::Read && mode == ReadMode::Move as u32)
            {
                continue;
            }
            let p = body.view(word);
            let Root::Local(l) = p.root else { continue };
            let last = &mut whole[l as usize];
            if tag != Tag::Store {
                *last = NONE;
            } else if !p.whole() && field(body, word).is_none() {
                // LocalStores excludes variant and indirect writes. Treat every
                // nontrivial projection as a possible write to the whole value.
                *last = (*last).max(at);
            }
        }
        for (l, last) in whole.iter_mut().enumerate() {
            for &(row, value) in &stores[l] {
                let i = row as usize;
                let at = entry(i);
                if value != NONE {
                    *last = (*last).max(at);
                } else if let Some(key) = field(body, body.data[i][0]) {
                    let item = fields.entry(key).or_insert((at, body.data[i][1]));
                    if at > item.0 {
                        *item = (at, body.data[i][1]);
                    }
                }
            }
        }
        for (i, &tag) in body.tags.iter().enumerate() {
            if tag == Tag::Read
                && body.data[i][1] == ReadMode::Copy as u32
                && let Some(key) = field(body, body.data[i][0])
                && let Some(&(at, word)) = fields.get(&key)
                && whole[key.0 as usize] < at
                && at < end
                && at < entry(i)
                && entry(i) != NONE
                && body.value_ty(word) == Some(body.ty[i])
            {
                values.insert(i, word);
            }
        }
        Self(values)
    }
}

fn field(body: &Body, word: u32) -> Option<(u32, u32)> {
    let p = body.view(word);
    let Root::Local(l) = p.root else { return None };
    let mut steps = p.steps(body);
    match (steps.next(), steps.next()) {
        (Some(Proj::Field(k)), None) => Some((l, k)),
        _ => None,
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
