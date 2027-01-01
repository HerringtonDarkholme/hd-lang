//! `hd_driver`'s unit tests, over the `testing` facade (`src/testing.rs`):
//! one module per source file they test.

mod back;
mod count_audit_tests;
mod count_ops_tests;
mod crew;
mod diagnostics;
mod front;
#[cfg(not(target_arch = "wasm32"))]
mod std_bundle;
