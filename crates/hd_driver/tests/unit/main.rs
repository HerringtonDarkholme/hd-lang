//! `hd_driver`'s unit tests, over the `testing` facade (`src/testing.rs`):
//! one module per source file they test, and `support` for the shared
//! warm std store.

mod back;
mod count_audit_tests;
mod count_ops_tests;
mod crew;
mod diagnostics;
mod driver;
mod front;
mod lowered_cost;
mod own;
#[cfg(not(target_arch = "wasm32"))]
mod program_ir_tests;
mod std_bundle;
mod stdlib_input;
mod support;
