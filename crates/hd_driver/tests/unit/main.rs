//! `hd_driver`'s unit tests, over the `testing` facade (`src/testing.rs`):
//! one module per source file they test, and `support` for the shared
//! warm std store.

mod count_audit_tests;
mod count_ops_tests;
mod crew;
mod diagnostics;
mod driver;
mod layout_origin;
mod lowered_cost;
mod modules;
mod own;
#[cfg(not(target_arch = "wasm32"))]
mod package_index;
#[cfg(not(target_arch = "wasm32"))]
mod positions;
#[cfg(not(target_arch = "wasm32"))]
mod program_ir_tests;
mod skims;
mod std_bundle;
mod stdlib_input;
mod support;
mod switches;
