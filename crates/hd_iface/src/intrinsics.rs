//! What each intrinsic's lowering does with its arguments and its result,
//! for the stages after resolution: an intrinsic is a std declaration with
//! `@intrinsic("key")`. The signature shapes the compiler implements for a
//! key are the resolver's (`selfhost/src/resolve/intrinsics.hd`), which
//! checks each declaration against them once (`trait.impl.intrinsic.shape`);
//! every later stage, the backends included, reads an intrinsic call's
//! arguments by position under that guarantee.
//!
//! The compiler also gives four seeded std functions an intrinsic body
//! that no declaration names (`seed.rs`): `panic_message`, `box`,
//! `task_all` and `test_case`. Seeding builds their signatures, so they
//! have no row here.

/// How an intrinsic is lowered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lowering {
    /// In place, over values it is given whole.
    Plain,
    /// The compiler supplies its code as an ordinary body at each instance,
    /// which takes its arguments by its declared parameters as any function
    /// does ([`supplies_body`]).
    Body,
    /// A host operation that crosses the host boundary
    /// (`module.boundary.direction`): each parameter leaves hd through its
    /// boundary codec, and the result, a `Suspend[T]`'s `T`, enters hd
    /// through its own ([`crosses_host`]).
    Host,
    /// The parameters, by bit, that hold a raw address the intrinsic reads
    /// or writes memory through (`load_u32`, both of `copy`'s, `Ptr.read`):
    /// an access through one is an access of whatever owns that memory
    /// ([`raw_addresses`]).
    Raw(u8),
    /// The parameter, by bit, that holds the raw address the intrinsic
    /// makes its result from, a local reference (`Ptr.as_ref`,
    /// [`address_reference`]).
    Reference(u8),
    /// The parameter whose storage the result is a view of, sharing it
    /// without a copy (`bytes_slice`'s text): the result lives no longer
    /// than that argument's owner keeps it ([`view_argument`]). An empty
    /// view is the empty value and holds no block of the argument's.
    View(u8),
}

use Lowering::{Body, Host, Plain, Raw, Reference, View};

/// Every intrinsic key, sorted for a binary search. A static table: nothing
/// builds it at run time.
pub(crate) static INTRINSICS: &[(&str, Lowering)] = &[
    ("block_on", Plain),
    ("build_id", Body),
    ("bytes_at", Plain),
    ("bytes_index", Plain),
    ("bytes_index_pair", Plain),
    ("bytes_index_set", Plain),
    ("bytes_len", Plain),
    ("bytes_mismatch", Plain),
    ("bytes_slice", View(0)),
    ("caller_args", Plain),
    ("caller_location", Plain),
    ("char_from_scalar", Plain),
    ("char_scalar", Plain),
    ("count_release", Plain),
    ("count_retain", Plain),
    ("crossing_run", Body),
    ("crossing_sent", Body),
    ("crossing_unique", Body),
    ("dbg_printer", Body),
    ("dbg_write", Plain),
    ("debug_texts", Body),
    ("descriptor_glue_mask", Plain),
    ("downcast_mut", Plain),
    ("downcast_ref", Plain),
    ("entry_write", Plain),
    ("f32_from_bits", Plain),
    ("f32_to_bits", Plain),
    ("f64_from_bits", Plain),
    ("f64_to_bits", Plain),
    ("facts_of", Plain),
    ("fn_call", Plain),
    ("fn_mut_call", Plain),
    ("format_int", Plain),
    ("held_locks_add", Plain),
    ("int_count_ones", Plain),
    ("int_leading_zeros", Plain),
    ("int_max", Plain),
    ("int_min", Plain),
    ("int_rotate_left", Plain),
    ("int_rotate_right", Plain),
    ("int_trailing_zeros", Plain),
    ("int_widening_mul", Plain),
    ("int_wrapping_add", Plain),
    ("int_wrapping_mul", Plain),
    ("int_wrapping_sub", Plain),
    ("interface_of", Body),
    ("is_copy", Body),
    ("map_hash_seed", Plain),
    ("mem_atomic_add_u32", Raw(0b1)),
    ("mem_atomic_add_u64", Raw(0b1)),
    ("mem_atomic_and_u32", Raw(0b1)),
    ("mem_atomic_and_u64", Raw(0b1)),
    ("mem_atomic_cmpxchg_u32", Raw(0b1)),
    ("mem_atomic_cmpxchg_u64", Raw(0b1)),
    ("mem_atomic_fence", Plain),
    ("mem_atomic_load_u32", Raw(0b1)),
    ("mem_atomic_load_u64", Raw(0b1)),
    ("mem_atomic_notify", Raw(0b1)),
    ("mem_atomic_or_u32", Raw(0b1)),
    ("mem_atomic_or_u64", Raw(0b1)),
    ("mem_atomic_store_u32", Raw(0b1)),
    ("mem_atomic_store_u64", Raw(0b1)),
    ("mem_atomic_sub_u32", Raw(0b1)),
    ("mem_atomic_sub_u64", Raw(0b1)),
    ("mem_atomic_swap_u32", Raw(0b1)),
    ("mem_atomic_swap_u64", Raw(0b1)),
    ("mem_atomic_wait_u32", Raw(0b1)),
    ("mem_atomic_xor_u32", Raw(0b1)),
    ("mem_atomic_xor_u64", Raw(0b1)),
    ("mem_copy", Raw(0b11)),
    ("mem_fill", Raw(0b1)),
    ("mem_grow", Plain),
    ("mem_load_u16", Raw(0b1)),
    ("mem_load_u32", Raw(0b1)),
    ("mem_load_u64", Raw(0b1)),
    ("mem_load_u8", Raw(0b1)),
    ("mem_new_string", Plain),
    ("mem_pages", Plain),
    ("mem_ref_address", Plain),
    ("mem_store_u16", Raw(0b1)),
    ("mem_store_u32", Raw(0b1)),
    ("mem_store_u64", Raw(0b1)),
    ("mem_store_u8", Raw(0b1)),
    ("mem_string_bytes", Plain),
    ("panic", Plain),
    ("path_is_windows", Plain),
    ("ptr_align_of", Plain),
    ("ptr_mut", Reference(0b1)),
    ("ptr_needs_drop", Plain),
    ("ptr_offset", Plain),
    ("ptr_read", Raw(0b1)),
    ("ptr_ref", Reference(0b1)),
    ("ptr_size_of", Plain),
    ("ptr_write", Raw(0b1)),
    ("ref_identity", Plain),
    ("repl_write", Plain),
    ("serve", Body),
    ("simd_all", Plain),
    ("simd_any", Plain),
    ("simd_bitcast", Plain),
    ("simd_cast", Plain),
    ("simd_cast_mask", Plain),
    ("simd_count", Plain),
    ("simd_dot_pairs", Plain),
    ("simd_eq", Plain),
    ("simd_first_n", Plain),
    ("simd_first_set", Plain),
    ("simd_ge", Plain),
    ("simd_gt", Plain),
    ("simd_interleave", Plain),
    ("simd_lane", Plain),
    ("simd_le", Plain),
    ("simd_load", Plain),
    ("simd_load_str", Plain),
    ("simd_lookup16", Plain),
    ("simd_lt", Plain),
    ("simd_mask_splat", Plain),
    ("simd_max", Plain),
    ("simd_min", Plain),
    ("simd_ne", Plain),
    ("simd_reduce_max", Plain),
    ("simd_reduce_min", Plain),
    ("simd_reduce_sum", Plain),
    ("simd_reverse", Plain),
    ("simd_saturating_add", Plain),
    ("simd_saturating_sub", Plain),
    ("simd_select", Plain),
    ("simd_set_lanes", Plain),
    ("simd_splat", Plain),
    ("simd_store", Plain),
    ("simd_sum_pairs", Plain),
    ("simd_swizzle_dyn", Plain),
    ("simd_test", Plain),
    ("simd_to_bitmask", Plain),
    ("simd_widen", Plain),
    ("simd_with_lane", Plain),
    ("snapshot_update", Plain),
    ("step_foreign", Plain),
    ("step_mode", Plain),
    ("step_pick", Body),
    ("step_sent", Body),
    ("string_from_bytes", Plain),
    ("string_lower", Plain),
    ("string_upper", Plain),
    ("stub_as", Body),
    ("task_abandon", Plain),
    ("task_all_frame", Plain),
    ("task_cleanup_frame", Plain),
    ("task_idle_hook", Plain),
    ("task_pending_frame", Plain),
    ("task_race_frame", Plain),
    ("task_step_frame", Host),
    ("task_thread_frame", Plain),
    ("task_wait_cell", Plain),
    ("task_wait_frame", Plain),
    ("task_wait_signal", Plain),
    ("thread_spawn", Plain),
    ("threads_reachable", Plain),
    ("type_id_of", Plain),
    ("type_number", Body),
    ("wire_put", Body),
    ("wire_take", Body),
];

/// How intrinsic `key` is lowered, or `None` when none has that key.
#[must_use]
pub(crate) fn lowering(key: &str) -> Option<Lowering> {
    INTRINSICS
        .binary_search_by(|(k, _)| (*k).cmp(key))
        .ok()
        .map(|i| INTRINSICS[i].1)
}

/// The parameters of intrinsic `key`, by bit, that hold an address it
/// accesses memory through or makes a reference from; 0 for any other key.
#[must_use]
pub fn raw_addresses(key: &str) -> u8 {
    match lowering(key) {
        Some(Raw(parameters) | Reference(parameters)) => parameters,
        _ => 0,
    }
}

/// Whether intrinsic `key` makes a local reference from a raw address, as
/// `Ptr.as_ref` and `Ptr.as_mut` declare; `false` for any other key.
#[must_use]
pub fn address_reference(key: &str) -> bool {
    matches!(lowering(key), Some(Reference(_)))
}

/// The parameter whose storage intrinsic `key` returns a view of; `None`
/// for any other key.
#[must_use]
pub fn view_argument(key: &str) -> Option<u8> {
    match lowering(key) {
        Some(View(parameter)) => Some(parameter),
        _ => None,
    }
}

/// Whether intrinsic `key` is a host operation whose arguments and result
/// cross the host boundary through their codecs; `false` for any other key.
#[must_use]
pub fn crosses_host(key: &str) -> bool {
    lowering(key) == Some(Host)
}

/// Whether the compiler supplies intrinsic `key`'s code as an ordinary
/// body; `false` for any other key. A call of one passes its arguments as a
/// call of any function does, by the declared parameters.
#[must_use]
pub fn supplies_body(key: &str) -> bool {
    lowering(key) == Some(Body)
}

#[cfg(test)]
mod tests {
    use super::{INTRINSICS, view_argument};

    #[test]
    fn a_view_is_a_declared_fact_of_its_row() {
        assert_eq!(view_argument("bytes_slice"), Some(0));
        assert_eq!(view_argument("string_from_bytes"), None);
        assert_eq!(view_argument("no_such_key"), None);
    }

    #[test]
    fn the_table_is_sorted_with_one_row_per_key() {
        assert!(INTRINSICS.windows(2).all(|w| w[0].0 < w[1].0));
    }
}
