//! What the Rust compiler still reads of an owned body.
//!
//! The ownership passes themselves are hd: `selfhost/src/own/run.hd` runs
//! them over one body in the optimizer stage, and
//! `selfhost/src/tir/owned/verify.hd` verifies their output.

mod reason;

pub use reason::Reason;
