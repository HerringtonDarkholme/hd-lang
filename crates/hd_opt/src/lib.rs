//! What Rust still holds of the optimizer, which is hd
//! (`selfhost/src/opt`): the pipelines as data, with their flags, knobs and
//! content key, and the table that picks one per (engine target, level);
//! the build's gates; and what the driver answers the inliner with. It
//! never depends on `hd_mono` or `hd_wasm`.

pub mod inline;
pub mod passes;
pub mod steps;
