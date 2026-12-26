#![forbid(unsafe_code)]
//! `hd_check`: what the driver reads of hd's checker, which is hd code
//! (`selfhost/src/check`) that the front stage runs: the frame of a module's
//! checked bodies, errors and facts ([`ported`]), and the few questions about
//! types and declarations that later passes ask in Rust.

mod c_types;
pub mod comparison;
mod copy;
pub mod host;
pub mod init;
pub mod ported;
mod render;
pub mod tests;

use hd_base::Span;

pub use c_types::{c_handle, c_param, c_result};
pub use copy::{CopyAnswer, copy_answer};
pub use render::{FieldNames, render};

/// A reference to `dbg` in source: the call, or the path used as a value
/// (`module.dbg.release`). It holds the same in every build profile, so
/// the profile decides what it means, not the checker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DbgRef {
    pub span: Span,
    /// A call, whose fix-it deletes the statement.
    pub call: bool,
}
