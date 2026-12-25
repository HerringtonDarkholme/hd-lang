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

/// Symbolic runtime identities for tests that build a unit by hand. Program
/// behaviour is exercised through driver builds with the actual std runtime.
#[must_use]
pub fn runtime() -> crate::Runtime {
    let keys: Vec<_> = crate::runtime_items(false, false)
        .iter()
        .enumerate()
        .map(|(i, _)| Some(hd_base::Hash128((1u128 << 127) + i as u128)))
        .collect();
    // ruled out: the test supplies one key for every runtime_items entry.
    crate::emit::required(
        crate::Runtime::from_keys(&keys),
        "the tests define every runtime key",
    )
}

pub mod boundary {
    pub use crate::boundary::{
        CallRes, LCodec, LEnum, LHandle, LNamed, LTy, package_module, record_package_interface,
    };
}
pub mod bulk {
    pub use crate::bulk::{copy, fill};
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
    pub use crate::layout::{read_discr, variant_steps};
}
pub mod module {
    pub use crate::module::{
        Address, CYCLIC, Count, DataAddr, DataId, DescriptorKey, Func, Global, HEADER, HEAP,
        Import, Ins, Module, Of, STATIC_BASE, Site, Sym, SymId, Symbols, Val, WasmVal, Word, mem,
    };
}
pub mod op {
    pub use crate::op::{LabelListId, Op};
}
pub mod opt {

    pub use crate::opt::{
        Live, ZeroEdges, basic_blocks, coalesce, copy_sources, drops, live_after, zero_edges,
    };
    pub mod constant {
        pub use crate::opt::constant::{compact_tees, evaluate, run, run_with};
    }
    pub mod facts {
        pub use crate::opt::facts::{ACCESSES_IN_BOUNDS, facts, op_facts};
    }
    pub mod live_set {
        pub use crate::opt::live_set::{Set, Sets, hash_probes};
    }
}
pub mod rt {
    #[cfg(feature = "checked-report")]
    pub use crate::rt::checked_kind;
    pub use crate::rt::{
        Counted, Elem, Helper, HostCounts, RefLayout, RefRead, RootProvider, ShimSyms,
    };
    pub mod row {
        pub use crate::rt::row::{RowAdapter, RowEntry};
    }
}
pub mod task {
    pub use crate::task::{
        BORROWED_DROP, CANCELLED, DONE, F_CANCEL, F_POLL, F_SAVED, HostArg, HostRes, LEAF_ARGS,
        W_READY, W_SLOT, flags_or, guard_frame,
    };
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
