//! Every driver integration test, linked once: one binary per crate keeps the
//! compiler from relinking and from starting a process for each file.
//! `conformance.rs` stays a separate target (CI runs it on its own).
//!
//! A test here checks what a fixture cannot show: counters and cost at two
//! sizes, the cache and warm rebuilds, executors, host linking and APIs. A
//! check that puts hd source in and expects diagnostics, output or the
//! linked functions is a stage case under `tests/cases/` (#1975).

mod all_wakes;
mod allocator_init;
mod c_tables;
mod checker;
mod claim_order;
mod collect_again;
mod columns;
mod competing_drivers;
mod declaration_edit_work;
mod emitted_unit_edit;
mod fixture_roots;
mod fixture_views;
mod forgotten_reads;
mod gate_flip;
mod host_drive_slots;
mod iface_codec;
mod instantiation_depth;
mod instruction_origins;
mod json_keyed_work;
mod json_object_remove;
mod link_again;
mod owned_instance_edit;
mod owned_package_edit;
mod owned_release_edit;
mod pathological;
mod recursive_layouts;
mod release_profile_run;
mod resolved;
mod reuse_ifaces;
mod scan_reuse;
mod scenario_cancel;
mod scenario_cleanup;
mod session_store;
mod shared_heap;
mod std_interfaces;
mod struct_chain_size;
mod structure_specialize;
mod task_orders;
mod test_plan;
mod unicode_fixture;
mod validate_pattern;
mod warm_source_reads;

/// One content-addressed store shared by every test that only checks what
/// a build produces, over the checked std that all tests read.
/// Keep neither emitted units (#2423) nor loan facts (#3342).
/// Otherwise a concurrent build with the same exports can replace the
/// loan facts between measurements and change the work a test counts.
/// A cache reuse test uses a store of its own, `hd_testkit::warm_std_store`.
pub struct Shared(&'static hd_cache::OverlayStore<'static>);

pub fn warm_store() -> Shared {
    static STORE: std::sync::OnceLock<hd_cache::OverlayStore<'static>> = std::sync::OnceLock::new();
    Shared(STORE.get_or_init(hd_testkit::warm_std_store))
}

impl Shared {
    fn keeps(kind: hd_cache::EntryKind) -> bool {
        !matches!(kind, hd_cache::EntryKind::Unit)
    }
}

impl hd_cache::CacheStore for Shared {
    fn get(
        &self,
        kind: hd_cache::EntryKind,
        key: &hd_base::Hash128,
    ) -> Option<std::sync::Arc<[u8]>> {
        if !Self::keeps(kind) {
            return None;
        }
        self.0.get(kind, key)
    }
    fn put(&self, kind: hd_cache::EntryKind, key: &hd_base::Hash128, bytes: &[u8]) {
        if Self::keeps(kind) {
            self.0.put(kind, key, bytes);
        }
    }
    fn touch(&self, kind: hd_cache::EntryKind, key: &hd_base::Hash128) {
        self.0.touch(kind, key);
    }
}

mod map_seed_runtime;

mod supplied_tuple_specialize;

mod path_dialect_runtime;
mod wasm_target;
