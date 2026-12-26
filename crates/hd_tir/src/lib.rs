#![forbid(unsafe_code)]
//! `hd_tir`: what the Rust side of the compiler knows of TIR
//! (`crates/hd_tir/DESIGN.md` §4.13.11), the IR that the stages in hd make and
//! read (`selfhost/src/tir`): a body as its bytes, with what the driver asks
//! of one ([`body`]), and what the ownership passes report ([`own`]).

pub mod body;
pub mod own;
mod pack;

pub use body::{Body, BodyKind, Capture, Edits, SourceAt};

/// The absent ID, as the wire forms of the stages write it.
pub const NONE: u32 = u32::MAX;

/// An index of a program's part as the `u32` that the wire forms hold.
#[must_use]
pub fn u32_of(i: usize) -> u32 {
    // ruled out: each part is a list that a stage wrote, whose count is a `u32`.
    u32::try_from(i).expect("a program's part has fewer than 2^32 of anything")
}
