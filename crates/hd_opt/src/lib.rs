//! `hd_opt`: the optimizer. It holds the pipelines as data, with their
//! flags, knobs and content key, and the table that picks one per (engine
//! target, level); `plan`, the body passes each pipeline that plans runs
//! as `hd_mono::plan::Planner`; and the optimizations that rewrite
//! TIR before the ownership passes (`inline`), and after them (`prove`,
//! `select`); and the whole-program
//! analyses whose result a backend consumes (`whole`). It depends on `hd_mono`, never the
//! reverse, and never on `hd_wasm`.

pub mod cleanup;
pub mod clone_copy;
pub mod control;
pub mod dead;
pub mod fact_specialize;
pub mod inline;
pub mod known_ctor;
pub mod known_variant;
pub mod passes;
pub mod prove;
pub mod select;
pub mod simd_reference;
pub mod sroa;
pub mod static_data;
pub mod steps;
pub mod structure_specialize;
pub mod tag_map;
pub mod unroll;
mod unused;
pub mod value_flow;
pub mod whole;
