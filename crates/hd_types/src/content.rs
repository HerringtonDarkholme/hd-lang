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
    /// The hash of `t`.
    pub fn hash(
        &mut self,
        (pool, paths, syms): (&InternPool, &PathTable, &ShardedInterner),
        t: Ty,
    ) -> Hash128 {
        let mut stack = vec![(t, false)];
        while let Some((u, ready)) = stack.pop() {
            if self.0.contains_key(&u) {
                continue;
            }
            if !ready {
                stack.push((u, true));
                let mut parts = Vec::new();
                pool.parts(u, &mut Vec::new(), &mut parts);
                stack.extend(parts.into_iter().map(|part| (part, false)));
                continue;
            }
            let known = |part: Ty| self.0.get(&part).copied();
            let mut tables = TableWriter::hashing(pool, paths, syms, &known);
            let row = tables.ty(u);
            let mut w = Writer::default();
            tables.write(&mut w);
            w.u32(row);
            let mut h = StableHasher::new("type-content");
            h.bytes(&w.bytes);
            self.0.insert(u, h.finish());
        }
        // ruled out: `t` missing; the loop made it, as its last type.
        self.0[&t]
    }
}

#[cfg(test)]
mod tests {
    use super::Contents;
    use crate::intern::{PathTable, ShardedInterner};
    use crate::{InternPool, Ty};
    use hd_base::Hash128;

    /// The hash of a nest of tuples `depth` deep, and how many types it took,
    /// in a run that declares `before` first.
    fn nest(depth: usize, before: &[&str]) -> (Hash128, usize) {
        let (pool, paths, syms) = (
            InternPool::new(),
            PathTable::new(),
            ShardedInterner::default(),
        );
        for name in before {
            pool.declared(paths.item("app", "values", name));
        }
        let mut t = pool.declared(paths.item("app", "values", "Point"));
        for _ in 0..depth {
            t = pool.tuple(&[t, t, Ty::I32]);
        }
        let mut contents = Contents::default();
        let hash = contents.hash((&pool, &paths, &syms), t);
        (hash, contents.0.len())
    }

    /// The hash is the content's, whatever the numbers of the run; and each
    /// type is hashed once, where a level names the one below it twice.
    #[test]
    fn a_hash_ignores_the_order_of_a_run_and_takes_a_step_per_type() {
        for depth in [4, 64] {
            let (hash, types) = nest(depth, &[]);
            assert_eq!(nest(depth, &["Earlier", "Other"]).0, hash);
            assert_ne!(nest(depth + 1, &[]).0, hash);
            assert_eq!(types, depth + 2);
        }
    }
}
