//! Emitted prerequisite errors, with constant-size speculative checkpoints.
//!
//! Like rustc's `reported_trait_errors`, membership is by semantic predicate,
//! not rendered diagnostics. The caller supplies its failed type and context.

use hd_base::HashSet;
use std::hash::Hash;

/// A diagnostic root already known closed: one shallow/cache lookup, no walk.
/// Discovering a partially open root's resolution is not diagnostic-key work.
#[must_use]
pub fn closed_report_root(
    infer: &hd_types::InferTable,
    pool: hd_types::Types<'_>,
    root: hd_types::Ty,
) -> Option<hd_types::Ty> {
    let root = infer.shallow_or_closed(pool, root);
    (!pool.has_infer(root) && !pool.has_assoc(root) && !pool.has_poison(root)).then_some(root)
}

#[derive(Clone)]
pub struct Reported<K> {
    seen: HashSet<K>,
    added: Vec<K>,
}

impl<K: Eq + Hash> PartialEq for Reported<K> {
    fn eq(&self, other: &Self) -> bool {
        self.seen == other.seen && self.added == other.added
    }
}

impl<K: Copy + Eq + Hash> Default for Reported<K> {
    fn default() -> Self {
        Self {
            seen: HashSet::default(),
            added: Vec::new(),
        }
    }
}

impl<K: Copy + Eq + Hash> Reported<K> {
    /// Whether this prerequisite was already reported.
    #[must_use]
    pub fn contains(&self, key: &K) -> bool {
        self.seen.contains(key)
    }

    /// Records one newly emitted error; duplicate insertions keep the old mark.
    pub fn insert(&mut self, key: K) {
        if self.seen.insert(key) {
            self.added.push(key);
        }
    }

    /// A constant-size checkpoint.
    #[must_use]
    pub fn mark(&self) -> usize {
        self.added.len()
    }

    /// Removes only entries introduced after the checkpoint.
    pub fn rollback(&mut self, mark: usize) {
        while self.added.len() > mark {
            if let Some(key) = self.added.pop() {
                self.seen.remove(&key);
            }
        }
    }
}
