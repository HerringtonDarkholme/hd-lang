//! `wasmtime.rs` in a build without the `wasmtime` feature, whose stages run on
//! Node.

/// Why this build lacks the engine.
pub(crate) const UNAVAILABLE: Option<&str> =
    Some("this build of hd has no wasmtime engine; rebuild with `--features wasmtime`");
