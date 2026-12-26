#![forbid(unsafe_code)]
//! `hd_tir`: TIR (`crates/hd_tir/DESIGN.md` §4.13.11; `docs/compiler/data-structures.md` §3.18):
//! one typed IR per body in columns (`ir`), and its wire form with
//! entry-local tables and the TIR hash (`wire`).

pub mod inline;
pub mod ir;
pub mod opaque;
/// The instantiation chain limit shared by opaque results and layout (§13.4).
pub const MAX_CHAIN: u32 = 256;
pub mod own;
pub mod replay;
pub mod wire;
pub mod work;

pub use ir::{Body, BodyKind, Callee, ChoiceKind, PrimOp, Ref, Tag, TirBuilder};
