#[test]
fn aliases_and_trials_restore_original_causes() {
    hd_check::testing::trials_restore_alias_roots_and_recycled_instruction_ids();
}

#[test]
fn alias_work_scales_at_width_1000_and_depth_20() {
    hd_check::testing::alias_lookup_work_is_linear_in_width_at_twenty_hops();
}

#[test]
fn opaque_store_invalidation_does_not_scan_stored_roots() {
    hd_check::testing::opaque_store_invalidation_is_constant_and_rollback_restores_it();
}

#[test]
fn deferred_origins_allow_unknown_consumer_first_and_propagate_only_after_failure() {
    hd_check::testing::pending_origin_protocol();
}

#[test]
fn pending_result_link_work_scales_at_width_1000() {
    let small = hd_check::testing::pending_origin_link_work(100);
    let large = hd_check::testing::pending_origin_link_work(1000);
    assert!(small > 0);
    assert!(large <= small * 11, "tenfold width: {small} -> {large}");
    eprintln!(
        "origin pending links: width100={small}, width1000={large}; metadata={:?}",
        hd_check::testing::origin_metadata_sizes()
    );
}
