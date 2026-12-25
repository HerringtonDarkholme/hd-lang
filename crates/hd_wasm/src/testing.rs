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
//! the cost tests read (`cycle_graph`, `module`), one add per unit of
//! work they count.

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
pub mod cycle_graph {
    pub use crate::cycle_graph::{Graph, Growth, Ranks, Shape};
}
pub mod emit {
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
}
pub mod module {
    pub use crate::module::{Module, Val};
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

/// How the instances of a link split into requests.
pub mod emission {
    pub use crate::emission::{BATCH, batches};
}
