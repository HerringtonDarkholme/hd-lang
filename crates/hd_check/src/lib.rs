#![forbid(unsafe_code)]
//! `hd_check`: body checking that emits TIR (`crates/hd_tir/DESIGN.md` §4.13)
//! over `hd_types` (`InternPool`, `InferTable`, the solver) and
//! `hd_tir::ir`, plus the checking stages beyond bodies (the header checks
//! that need goals, test overlay, init order). It reads syntax and
//! interfaces and writes TIR; nothing downstream reads syntax.

mod access;
mod binding_effects;
pub mod body;
mod call;
mod callable;
pub mod caller;
pub mod closure_sources;
mod coll;
mod collide;
pub mod comparison;
pub mod conflicts;
mod conform;
pub mod crossing;
mod dbg;
mod frames;
pub use dbg::DbgRef;
pub mod delegate;
mod dep_results;
pub mod derive;
mod dupfacts;
mod dynref;
mod elem_refs;
pub mod error;
mod expr;
mod facts;
pub mod fork;
pub mod newtype;
pub use dupfacts::{SlotTypes, check_duplicate_facts, declaration_types, layer_types};
pub use facts::{
    FactSource, FactTarget, check_decl_facts, check_enum_tagging_decls, check_fact_list,
    check_facts,
};

mod capture_fixes;
pub mod flow;
mod fnref;
pub mod header;
pub mod host;
pub mod init;
pub mod inst_cycles;
mod interp_spec;
mod join;
mod literal_builder;
mod literals;
mod local;
mod local_refs;
mod local_rows;
mod marker_part;
mod moves;
pub mod opt_ins;
pub mod package;
pub use moves::{CopyAnswer, copy_answer};
mod opaque;
mod pat;
pub mod ported;
mod privacy;
mod promote;
mod providers;
mod receiver;
mod refs;
mod regions;
pub mod remote;
mod render;
mod repair;
mod report_origins;
mod reported_bounds;
#[cfg(debug_assertions)]
mod restored;
mod result_cycles;
pub mod results;
mod rows;
mod speculative;
pub mod stages;
mod step;
pub mod structure;
#[cfg(feature = "testing")]
pub mod testing;
pub mod tests;
mod traits_in_scope;
mod trial;
mod ty;
mod update;
mod using;
mod value;
mod wire_crossing;
pub mod work;
mod writable;
mod written_bounds;

pub use body::{
    BodyCx, DefaultInput, TestsView, check_default, check_fn, check_fn_with_inferred,
    default_body_def,
};
pub use call::MethodIndex;
pub use conform::{AssocFaults, assoc_faults, omitted_trait_methods};
pub use local_refs::declarations as local_ref_declarations;
pub use render::{FieldNames, render};
pub use traits_in_scope::TraitsInScope;
