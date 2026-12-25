//! Every driver integration test, linked once: one binary per crate keeps the
//! compiler from relinking and from starting a process for each file.
//! `conformance.rs` stays a separate target (CI runs it on its own).
//!
//! A test here checks what a fixture cannot show: counters and cost at two
//! sizes, the cache and warm rebuilds, executors, host linking and APIs. A
//! check that puts hd source in and expects diagnostics, output or the
//! linked functions is a stage case under `tests/cases/` (#1975).

mod address_globals;
mod all_wakes;
mod allocator_init;
mod annotate;
mod ascii_case_work;
mod block_decorator;
mod c_tables;
mod checker;
mod claim_order;
mod closure_exit_rows;
mod coherence_scale;
mod competing_drivers;
mod context_values;
mod dbg_release;
mod declaration_edit_work;
mod derive_members;
mod derive_run;
mod dyn_diamond_work;
mod early_cutoff;
mod emitted_unit_edit;
mod entry_point;
mod exit;
mod fixture_roots;
mod fixture_views;
mod forgotten_reads;
mod function_reference_lowered;
mod function_references;
mod function_value_loan_work;
mod function_value_native_drop;
mod gate_flip;
mod generics_determinism;
mod header_goals;
mod hooked_drops;
mod host_defaults_work;
mod host_drive_slots;
mod impl_universe;
mod import_fix_line_endings;
mod inferred_rows_run;
mod inherent_numeric_families;
mod init_cycle_run;
mod inlined_callee_edit;
mod instantiation_depth;
mod instruction_origins;
mod join_once;
mod json_keyed_work;
mod json_object_remove;
mod json_regular_size;
mod layout_replay_off;
mod lazy_borrow_work;
mod lazy_ifaces;
mod least_common_type_run;
mod loan_facts;
mod map_run;
mod match_decision_tree_run;
mod match_work;
mod method_chain_depth;
mod module_row_work;
mod module_scope_work;
mod object_cache;
mod opaque_bounds_work;
mod owned_instance_edit;
mod owned_package_edit;
mod owned_release_edit;
mod package_inputs;
mod parallel_bodies;
mod pathological;
mod profile_handles;
mod program_view_work;
mod provider_evidence_work;
mod recursive_layouts;
mod release_profile_run;
mod resume_dispatch;
mod reuse_ifaces;
mod row_aliases;
mod rows_determinism;
mod runtime;
mod same_name_packages;
mod scenario_cancel;
mod scenario_cleanup;
mod sealed_blankets;
mod session_store;
mod shared_heap;
mod std_drop_invariant;
mod std_interfaces;
mod std_stages;
mod struct_chain_size;
mod structure_run;
mod structure_specialize;
mod suspension_frame_work;
mod test_plan;
mod tests_block_impls;
mod tests_block_shape;
mod track_caller_dependency;
mod trials;
mod type_depth;
mod unlowered_intrinsic;
mod unread_binding_literal;
mod validate_pattern;
mod warm_source_reads;

/// The facade each test package's bare folder needs: `(module, mod.hd,
/// text)` for a module that a program uses from outside its folder. A
/// folder without `mod.hd` re-exports nothing (`module.vis.parent.root`),
/// so its parent's `mod.hd` names what other modules may use.
const FACADES: &[(&str, &str, &str)] = &[
    (
        "lib/defs.hd",
        "lib/mod.hd",
        include_str!("programs/facades/lib_defs.hd"),
    ),
    (
        "prod/defs.hd",
        "prod/mod.hd",
        include_str!("programs/facades/prod_defs.hd"),
    ),
    (
        "base/defs.hd",
        "base/mod.hd",
        include_str!("programs/facades/base_defs.hd"),
    ),
    (
        "geo/shapes.hd",
        "geo/mod.hd",
        include_str!("programs/facades/geo_shapes.hd"),
    ),
    (
        "geo/records.hd",
        "geo/mod.hd",
        include_str!("programs/facades/geo_records.hd"),
    ),
    (
        "shop/catalog.hd",
        "shop/mod.hd",
        include_str!("programs/facades/shop_catalog.hd"),
    ),
    (
        "ring/a.hd",
        "ring/mod.hd",
        include_str!("programs/facades/ring_a.hd"),
    ),
    (
        "mix/b.hd",
        "mix/mod.hd",
        include_str!("programs/facades/mix_b.hd"),
    ),
    (
        "shop/a.hd",
        "shop/mod.hd",
        include_str!("programs/facades/shop_a.hd"),
    ),
    (
        "geo/keys.hd",
        "geo/mod.hd",
        include_str!("programs/facades/geo_keys.hd"),
    ),
    (
        "shapes/options.hd",
        "shapes/mod.hd",
        include_str!("programs/facades/shapes_options.hd"),
    ),
    (
        "service/load.hd",
        "service/mod.hd",
        include_str!("programs/facades/service_load.hd"),
    ),
    (
        "user/types.hd",
        "user/mod.hd",
        include_str!("programs/facades/user_types.hd"),
    ),
    (
        "stats/calc.hd",
        "stats/mod.hd",
        include_str!("programs/facades/stats_calc.hd"),
    ),
];

/// Adds to `src` the facade of each module of [`FACADES`] it holds.
pub fn add_facades(src: &mut hd_project::MemorySources) {
    use hd_project::SourceSet as _;
    for (module, facade, text) in FACADES {
        if src.read(module).is_some() {
            src.insert(facade, text);
        }
    }
}

/// One content-addressed store shared by every test that only checks what
/// a build produces: std compiles once for the process.
/// Keep neither emitted units (#2423) nor finished objects (#3342).
/// Otherwise a concurrent build with the same exports can replace the
/// object pack between measurements and change the work a test counts.
/// Cache reuse tests use their own stores.
pub struct Shared(&'static hd_cache::MemoryStore);

pub fn warm_store() -> Shared {
    static STORE: std::sync::OnceLock<hd_cache::MemoryStore> = std::sync::OnceLock::new();
    Shared(STORE.get_or_init(hd_cache::MemoryStore::default))
}

impl std::ops::Deref for Shared {
    type Target = hd_cache::MemoryStore;
    fn deref(&self) -> &hd_cache::MemoryStore {
        self.0
    }
}

impl Shared {
    fn keeps(kind: hd_cache::EntryKind) -> bool {
        use hd_cache::EntryKind::{Finish, Unit};
        !matches!(kind, Unit | Finish)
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
mod trait_reference_coverage;

mod supplied_tuple_specialize;

mod path_dialect_runtime;
mod wasm_target;
