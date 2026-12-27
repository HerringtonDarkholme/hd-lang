//! A set of items per interned type, each made once from its own items
//! and its parts' sets: what a type names at any depth, for every type a
//! run asks about. A walk per question visited a type nested n deep n
//! times when n questions each named one level of it (#3342); this visits
//! each distinct type once for the memo's life.

use std::sync::Arc;

use hd_base::{HashMap, SliceSort as _};

use crate::{InternPool, Ty};

/// An item of a [`PartSets`] set, ordered by its id: an interned id has
/// no order of its own.
pub trait Item: Copy + Eq {
    fn id(self) -> u32;
}

impl Item for hd_base::DefId {
    fn id(self) -> u32 {
        self.raw()
    }
}

impl Item for Ty {
    fn id(self) -> u32 {
        self.0
    }
}

impl Item for u32 {
    fn id(self) -> u32 {
        self
    }
}

/// Each type's set, sorted by id, made on first use ([`PartSets::of`]).
///
/// A type whose own items and smaller parts' items are all in its largest
/// part's set shares that set: in a nest `W[W[...]]` every level is one
/// set. Otherwise its set is a merge of its parts' sets.
/// Cost: one visit per distinct type for the memo's life; per type, a
/// binary search per item of its own and of its parts but the largest,
/// and a copy of its set only when it holds an item its largest part
/// lacks. So a nest of one generic declaration is linear in its depth,
/// and a nest of d distinct generic declarations copies d(d+1)/2 items,
/// one per declaration below each level.
pub struct PartSets<K> {
    memo: HashMap<Ty, Arc<[K]>>,
    made: u64,
}

impl<K> Default for PartSets<K> {
    fn default() -> Self {
        PartSets {
            memo: HashMap::default(),
            made: 0,
        }
    }
}

impl<K: Item> PartSets<K> {
    /// The types whose set this memo made: its work.
    #[must_use]
    pub fn made(&self) -> u64 {
        self.made
    }

    /// The set of `t`: the items `node` gives for it and for each part
    /// at any depth. `node(u, items, parts)` appends `u`'s own items and
    /// its parts, the same for every call on `u`. Made post-order on an
    /// explicit stack, so a type nested 20,000 deep needs no native
    /// recursion.
    pub fn of(
        &mut self,
        pool: &InternPool,
        t: Ty,
        mut node: impl FnMut(&InternPool, Ty, &mut Vec<K>, &mut Vec<Ty>),
    ) -> Arc<[K]> {
        if let Some(set) = self.memo.get(&t) {
            return set.clone();
        }
        let mut stack = vec![(t, false)];
        let (mut items, mut parts) = (Vec::new(), Vec::new());
        while let Some((u, expanded)) = stack.pop() {
            if self.memo.contains_key(&u) {
                continue;
            }
            items.clear();
            parts.clear();
            node(pool, u, &mut items, &mut parts);
            if !expanded {
                self.made += 1;
                stack.push((u, true));
                let memo = &self.memo;
                stack.extend(
                    (parts.iter())
                        .filter(|&&p| !memo.contains_key(&p))
                        .map(|&p| (p, false)),
                );
                continue;
            }
            let set = self.join(&mut items, &parts);
            self.memo.insert(u, set);
        }
        // ruled out: `t` missing; the loop made it, as its last type.
        self.memo.get(&t).cloned().unwrap_or_else(|| Arc::from([]))
    }

    /// The set of a type with own `items` and `parts`, each part's set
    /// made: the largest part's, when it holds every other item.
    fn join(&self, items: &mut Vec<K>, parts: &[Ty]) -> Arc<[K]> {
        // ruled out: a part missing; interned types are acyclic, so each
        // part was made before its whole.
        let sets: Vec<&Arc<[K]>> = parts.iter().filter_map(|p| self.memo.get(p)).collect();
        let largest = sets.iter().copied().max_by_key(|s| s.len());
        if let Some(big) = largest {
            let held = |k: &K| big.binary_search_by_key(&k.id(), |b| b.id()).is_ok();
            let others = sets.iter().filter(|s| !Arc::ptr_eq(s, big));
            if items.iter().all(held) && others.clone().all(|s| s.iter().all(held)) {
                return big.clone();
            }
            items.extend_from_slice(big);
            for s in others {
                items.extend_from_slice(s);
            }
        }
        items.sort_stable_by_key(|k| k.id());
        items.dedup();
        Arc::from(items.as_slice())
    }
}

#[cfg(test)]
mod tests {
    use super::PartSets;
    use crate::intern::PathTable;
    use crate::{AdtId, InternPool, Ty, TyData};

    fn node(pool: &InternPool, t: Ty, items: &mut Vec<u32>, parts: &mut Vec<Ty>) {
        if let TyData::Adt(AdtId::Declared(d), _) = pool.get(t) {
            items.push(d.raw());
        }
        pool.types().children(t, parts);
    }

    // #3342: a nest of one declaration n deep, asked about at every level
    // as each level's body does, makes n sets and copies none past the
    // first; a nest of distinct declarations copies one per level below.
    #[test]
    fn a_nest_asked_at_every_level_makes_each_set_once() {
        let (pool, paths) = (InternPool::new(), PathTable::new());
        let w = paths.item("app", "values", "W");
        let work = |n: usize, distinct: bool| {
            let mut sets = PartSets::default();
            let mut t = Ty::I32;
            let mut sizes = 0;
            for level in 0..n {
                let d = if distinct {
                    paths.item("app", "values", &format!("W{level}"))
                } else {
                    w
                };
                t = pool.intern_ty(&TyData::Adt(AdtId::Declared(d), pool.list(&[t])));
                sizes += sets.of(&pool, t, node).len();
            }
            (sets.made(), sizes)
        };
        let (small, large) = (work(7, false), work(28, false));
        assert_eq!((small, large), ((8, 7), (29, 28)));
        let (small, large) = (work(7, true), work(28, true));
        assert_eq!((small.0, large.0), (8, 29));
        assert_eq!((small.1, large.1), (28, 406));
    }

    #[test]
    fn a_type_nested_twenty_thousand_deep_makes_its_set_on_a_small_stack() {
        // cost: one thread, making the sets of one type of 20,000 levels.
        std::thread::Builder::new()
            .stack_size(32 << 10)
            .spawn(|| {
                let (pool, paths) = (InternPool::new(), PathTable::new());
                let w = paths.item("app", "values", "W");
                let mut t = Ty::I32;
                for _ in 0..20_000 {
                    t = pool.intern_ty(&TyData::Adt(AdtId::Declared(w), pool.list(&[t])));
                }
                let mut sets = PartSets::default();
                assert_eq!(&*sets.of(&pool, t, node), [w.raw()]);
                assert_eq!(sets.made(), 20_001);
            })
            .expect("thread")
            .join()
            .expect("no stack overflow");
    }
}
