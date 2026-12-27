//! What a type is, whatever the numbers it and its parts have in this run.
//!
//! Cost: one row per distinct type, once, with an explicit stack.

use crate::intern::{PathTable, ShardedInterner};
use hd_base::wire::Writer;
use hd_base::{Hash128, HashMap, StableHasher};

use crate::wire::TableWriter;
use crate::{InternPool, Ty};

/// Each type's hash, kept for one build: that of its row with its parts by
/// theirs, so a type that many hold is written once.
#[derive(Default, Debug)]
pub struct Contents(HashMap<Ty, Hash128>);

impl Contents {
    /// The hash of `t`; `None` for one that no entry holds
    /// ([`TableWriter::ty`]).
    pub fn hash(
        &mut self,
        (pool, paths, syms): (&InternPool, &PathTable, &ShardedInterner),
        t: Ty,
    ) -> Option<Hash128> {
        let mut stack = vec![(t, false)];
        while let Some((u, ready)) = stack.pop() {
            if self.0.contains_key(&u) {
                continue;
            }
            if !ready {
                stack.push((u, true));
                let mut parts = Vec::new();
                pool.types().children(u, &mut parts);
                stack.extend(parts.into_iter().map(|part| (part, false)));
                continue;
            }
            let known = |part: Ty| self.0.get(&part).copied();
            let mut tables = TableWriter::hashing(pool, paths, syms, &known);
            let row = tables.ty(u).ok()?;
            let mut w = Writer::default();
            tables.write(&mut w);
            w.u32(row);
            let mut h = StableHasher::new("type-content");
            h.bytes(&w.bytes);
            self.0.insert(u, h.finish());
        }
        self.0.get(&t).copied()
    }
}

#[cfg(test)]
mod tests {
    use crate::intern::PathKind;
    use hd_base::DefId;
    use hd_base::PathId;

    use super::*;
    use crate::{Prim, TyData, TyList};

    /// `(fn() -> i32 $ A + B, ..)`, whose traits and types get their numbers
    /// in one order or the other.
    fn numbered(flip: bool) -> Hash128 {
        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        let mut names = ["A", "B"];
        if flip {
            names.reverse();
            let _ = pool.product(pool.list(&[Ty::STRING, Ty::I32]), None);
        }
        let package = paths.intern(PathId::NONE, PathKind::Package, "app");
        let keys = names.map(|name| {
            let path = paths.intern(package, PathKind::Item, name);
            pool.intern_ty(&TyData::TraitValue {
                def: DefId::from_raw(path.raw()),
                args: TyList::EMPTY,
                bindings: Vec::new(),
            })
        });
        let row = pool.row(&crate::RowData {
            keys: keys.to_vec(),
            params: Vec::new(),
        });
        let f = pool.intern_ty(&TyData::Fn {
            params: TyList::EMPTY,
            result: Ty::I32,
            row,
            suspends: false,
            inputs: crate::Inputs::Fixed,
            deps: crate::FnDeps::NONE,
        });
        let whole = pool.product(pool.list(&[f, f]), None);
        Contents::default()
            .hash((&pool, &paths, &syms), whole)
            .expect("a finished type")
    }

    #[test]
    fn a_hash_ignores_the_order_that_types_were_made_in() {
        assert_eq!(numbered(false), numbered(true));
    }

    #[test]
    fn a_type_is_hashed_once_however_often_it_is_held() {
        // 2^64 leaves of 65 distinct types.
        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        let mut all = Contents::default();
        let mut hashes = hd_base::HashSet::default();
        let mut t = Ty::prim(Prim::I32);
        for _ in 0..64 {
            t = pool.product(pool.list(&[t, t]), None);
        }
        assert!(all.hash((&pool, &paths, &syms), t).is_some());
        assert_eq!(all.0.len(), 65);
        assert!(all.0.values().all(|hash| hashes.insert(*hash)));
    }
}
