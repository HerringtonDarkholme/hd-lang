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
//! the cost tests read (`module`), one add per unit of work they count.

/// [`crate::locate_layout_error`].
pub fn locate_layout_error(
    error: hd_base::NotImplemented,
    span: impl FnOnce() -> Option<hd_base::Span>,
) -> hd_base::NotImplemented {
    crate::locate_layout_error(error, span)
}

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
