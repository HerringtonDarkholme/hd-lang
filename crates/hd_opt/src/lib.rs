//! What Rust still holds of the optimizer, which is hd
//! (`selfhost/src/opt`): the pipelines as data, with their flags, knobs and
//! content key, and the table that picks one per (engine target, level);
//! and the build's gates.

pub mod passes;
pub mod steps;
