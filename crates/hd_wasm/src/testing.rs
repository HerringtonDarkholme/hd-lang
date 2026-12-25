//! What `tests/unit` reaches inside the backend: the feature `testing`,
//! which only the crate's own dev-dependency turns on, so a normal build
//! neither compiles nor exports it. The unit tests live outside `src` so
//! that a test build compiles this library once, not again in test mode
//! (`[lib] test = false`).
//!
//! One module per source module the tests reach, at the same path,
//! re-exporting what they call there; wrappers of crate-root items, since
//! a `pub` item at the root would be public API; and the assembler
//! harness's runtime, which `Module::default` links.
//!
//! Cost: nothing in a normal build; with the feature, the work counters
//! the cost tests read (`cycle_graph`, `emit::borrow`, `module`,
//! `opt::live_set`), one add per unit of work they count.

use hd_base::Hash128;

use crate::module::{Module, Sym, Val};
use crate::rt::Helper;

/// The gates of the optimized pipeline in a checked-profile build that
/// verifies its bodies between phases (`crate::verify`).
#[must_use]
pub fn optimized_gates() -> hd_opt::steps::Gates {
    hd_opt::steps::Gates::new(
        &hd_opt::passes::OPTIMIZED,
        hd_base::BuildProfile::Checked,
        false,
        true,
    )
}

/// Symbolic runtime identities for assembler-only tests. Program behaviour is
/// exercised through driver builds with the actual std runtime definitions.
#[must_use]
pub fn runtime() -> crate::Runtime {
    let keys: Vec<_> = crate::runtime_items(false, false)
        .iter()
        .enumerate()
        .map(|(i, _)| Some(Hash128((1u128 << 127) + i as u128)))
        .collect();
    // ruled out: the test supplies one key for every runtime_items entry.
    crate::emit::required(
        crate::Runtime::from_keys(&keys),
        "the assembler harness defines every runtime key",
    )
}

/// Assembler harness definitions, not a runtime implementation: these tests
/// validate linking and generated helper control flow, never ownership counts.
/// Keep their historical bump allocation while making every runtime symbol
/// explicit. Count/drop behaviour is covered by driver tests with std linked.
pub fn define_runtime(module: &mut Module) {
    let runtime = runtime();
    let keys = crate::runtime_items(false, false);
    for (i, (_, name)) in keys.into_iter().enumerate() {
        let (args, result) = match name {
            "collect" => (3, false),
            "due" | "marking" | "metadata" => (0, true),
            "alloc_class" | "lookup" | "type_of" => {
                (if name == "alloc_class" { 2 } else { 1 }, true)
            }
            "alloc"
            | "loan_shared"
            | "block_of"
            | "block_bytes"
            | "visit"
            | "release"
            | "release_known"
            | "release_acyclic"
            | "release_known_acyclic" => (1, true),
            "bind" | "forget" | "type_bind" => (2, false),
            _ => (1, false),
        };
        let mut f = module.func(
            format!("test-runtime:{name}"),
            vec![Val::I32; args],
            if result { vec![Val::I32] } else { vec![] },
        );
        if name == "alloc" {
            f.get(0);
            f.helper(Helper::Alloc);
        } else if result {
            f.i32(0);
        }
        module.define(Sym::Inst(Hash128((1u128 << 127) + i as u128)), f);
    }
    assert_eq!(module.runtime, runtime);
}

pub mod boundary {
    pub use crate::boundary::{
        CallRes, LCodec, LEnum, LHandle, LNamed, LTy, package_module, record_package_interface,
    };
}
pub mod bulk {
    pub use crate::bulk::{copy, fill, lower};
}
pub mod count_tests {
    pub use crate::count_tests::{Counts, lower, lower_with_work};
}
pub mod cycle_graph {
    pub use crate::cycle_graph::{Graph, Growth, Ranks, Shape};
}
pub mod emit {
    pub use crate::emit::payload::specialize;
    use hd_tir::ir::Body;

    type BodyTransform = fn(&crate::Input<'_>, &str, &Body) -> Option<Body>;
    thread_local! {
        static BODY_TRANSFORM: std::cell::Cell<Option<BodyTransform>> = const { std::cell::Cell::new(None) };
    }

    /// Run a backend stage over hand-built TIR with real program metadata.
    /// The callback may inspect that metadata and intern the types it needs.
    /// Test-only: one TLS read per link when unarmed; transforms only
    /// selected bodies when armed. No shipped build contains the hook.
    pub fn with_body_transform<R>(transform: BodyTransform, run: impl FnOnce() -> R) -> R {
        struct Restore(Option<BodyTransform>);
        impl Drop for Restore {
            fn drop(&mut self) {
                BODY_TRANSFORM.set(self.0);
            }
        }
        let _restore = Restore(BODY_TRANSFORM.replace(Some(transform)));
        run()
    }

    pub(crate) fn transformed_bodies(
        input: &crate::Input<'_>,
    ) -> Option<hd_base::HashMap<hd_base::InstId, Body>> {
        let transform = BODY_TRANSFORM.get()?;
        Some(
            input
                .order
                .iter()
                .filter_map(|&id| {
                    let original = (input.body)(id)?;
                    transform(input, &(input.path)(original.item), original).map(|body| (id, body))
                })
                .collect(),
        )
    }
    pub use crate::emit::{
        Ctl, FrameRefs, OnceCell, emit_tag_table, int_range, integer_const, low_u32, magic31,
        operand_range, tag_test_relation_for_testing,
    };
    pub mod borrow {
        pub use crate::emit::borrow::{ANY_FRAME, Borrows, CaptureOrigins};
    }
    pub mod control {
        pub use crate::emit::control::Stack;
    }
    pub mod value {
        pub use crate::emit::value::constant_origin;
    }
    pub mod refs {
        pub use crate::emit::refs::{bare_local, part_use, project_reference};
    }
    pub mod shape {
        pub use crate::emit::shape::{local_store, ref_local};
    }
    pub mod susp {
        pub use crate::emit::susp::{FRAME, save_area};
    }
    pub mod susp_spill {
        pub use crate::emit::susp_spill::{Plan, resident};
    }
}
pub mod frame_referents {
    pub use crate::frame_referents::{Guard, Plan, Referent};
}
pub mod layout {
    pub use crate::layout::{Disc, Discr, Enc, Leaf, Mem, flat_of, read_discr, variant_steps};
}
pub mod module {
    /// Runs initializer null-release compaction without the other link passes.
    pub fn drop_null_releases(module: &mut Module, id: SymId) -> bool {
        module.drop_null_releases(id)
    }
    pub use crate::module::{
        Address, BUF, CYCLIC, Count, DataAddr, DataId, DescriptorKey, Func, Global, HEADER, HEAP,
        Import, Ins, Module, Numbers, Of, Reached, STATIC_BASE, Site, Sym, SymId, Symbols, Val,
        WasmVal, Word, descriptor_slot, mem,
    };
}
pub mod op {
    pub use crate::op::{LabelListId, Op, simd};
}
pub mod opt {
    pub use crate::opt::fill::run as guarded_fill;
    pub use crate::opt::minmax::run as loop_minmax;
    pub use crate::opt::rotate::run as rotate_guard;
    pub use crate::opt::{
        Arity, Live, OPERAND_REACH, Rule, Settled, ZeroEdges, basic_blocks, blocks, blocks_with,
        buried_drops, coalesce, copy_sources, drops, exits, final_blocks_with, fold, forward,
        forward_with, ifs, inline_counts, live_after, live_once, live_rules, locals,
        locals_with_work, loop_bases, schedule, schedule_with, shapes, static_counts,
        static_values, zero_edges, zero_releases,
    };
    pub mod bounds {
        pub use crate::opt::bounds::{rewrite, run};
        pub use crate::opt::version_loop_bounds;
    }
    pub mod branch_shapes {
        pub use crate::opt::branch_shapes::run;
    }
    pub mod constant {
        pub use crate::opt::constant::{compact_tees, evaluate, run, run_with};
    }
    pub mod count_pairs {
        pub use crate::opt::count_pairs::{run, run_with};
    }
    pub mod facts {
        pub use crate::opt::facts::{
            ACCESSES_IN_BOUNDS, VECTORS_OPAQUE, clobbers, facts, op_facts, stack,
        };
    }
    pub mod operands {
        pub use crate::opt::operands::{Producers, Source, Starts};
    }
    pub mod peel {
        pub use crate::opt::peel::run;
    }
    pub mod empty_loops {
        pub use crate::opt::empty_loops::{rewrite, run};
    }
    pub mod byte_search {
        pub use crate::opt::byte_search::{rewrite, run};
    }
    pub mod shrink_wrap {
        pub use crate::opt::shrink_wrap::{rewrite, run};
    }
    pub mod threads {
        pub use crate::opt::threads::{SHARED, run};
    }
    pub mod buried {
        pub use crate::opt::buried::run;
    }
    pub mod live_set {
        pub use crate::opt::live_set::{Set, Sets, hash_probes};
    }
}
pub mod rt {
    #[cfg(feature = "checked-report")]
    pub use crate::rt::checked_kind;
    pub use crate::rt::{
        Counted, Elem, Helper, HostCounts, LIST_ELEMS, LIST_LEN, RefLayout, RefRead, RootProvider,
        ShimSyms, arity, helper,
    };
    pub mod row {
        pub use crate::rt::row::{RowAdapter, RowEntry, build};
    }
}
pub mod static_data {
    pub use crate::static_data::{Chunk, active, mark, section};
}
pub mod tables {
    use crate::module::Func;

    pub fn lower(
        f: &mut Func,
        allocate: impl FnMut(&[u8], u32, &[(u32, crate::module::DataAddr)]) -> crate::module::DataAddr,
    ) -> bool {
        crate::tables::lower(f, allocate)
    }
}
pub mod verify {
    use crate::module::{Func, SymId};

    /// [`crate::verify::body`]: `f` against properties `props`, a callee's
    /// arity from `funcs`.
    ///
    /// # Errors
    /// The first instruction that breaks one.
    pub fn body(
        f: &Func,
        props: u8,
        funcs: &dyn Fn(SymId) -> Option<(usize, usize)>,
    ) -> Result<(), String> {
        crate::verify::body(f, props, funcs)
    }
}
pub mod task {
    pub use crate::task::{
        BORROWED_DROP, CANCELLED, DONE, F_CANCEL, F_POLL, F_SAVED, HostArg, HostLeaf, HostRes,
        LEAF_ARGS, W_READY, W_SLOT, all_field, all_for, flags_or, guard_frame, host_cold,
        host_drive, leaf_drop, new_zeroed, pending_cold,
    };
}
pub mod tail {
    pub use crate::tail::lower;
}
pub mod wide {
    pub use crate::wide::{MAX_LOCALS, WIDTH, callee, calls, storage};
}

/// [`crate::locate_layout_error`].
pub fn locate_layout_error(
    error: hd_base::NotImplemented,
    span: impl FnOnce() -> Option<hd_base::Span>,
) -> hd_base::NotImplemented {
    crate::locate_layout_error(error, span)
}

/// Round-trip every emitted-unit record and reject truncated forms.
pub use crate::module::wire::tests::round_trip_records as unit_wire_records;

pub use crate::units::place_root;

/// Locate a positionless instance layout failure with its request and note sites.
pub fn locate_instance_layout_error(
    error: hd_base::NotImplemented,
    origin: impl FnOnce() -> Option<hd_base::Span>,
    declaration: impl FnOnce() -> Option<hd_base::Span>,
) -> hd_base::NotImplemented {
    crate::locate_instance_layout_error(error, origin, declaration)
}
