//! The counters of a run.

use std::collections::BTreeMap;

/// What one run did: its tasks, its cache hits and misses by entry kind, and
/// the time of each stage by the caller's clock.
#[derive(Default, Debug, Clone)]
pub struct Counters {
    pub tasks: BTreeMap<String, usize>,
    pub hits: BTreeMap<&'static str, usize>,
    pub misses: BTreeMap<&'static str, usize>,
    pub stage_ns: BTreeMap<String, u64>,
}

impl Counters {
    #[must_use]
    pub fn hit(&self, kind: &str) -> usize {
        self.hits.get(kind).copied().unwrap_or(0)
    }
    #[must_use]
    pub fn miss(&self, kind: &str) -> usize {
        self.misses.get(kind).copied().unwrap_or(0)
    }
}
