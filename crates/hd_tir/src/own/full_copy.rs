//! What `hd_check` and the driver share with the generated concatenations
//! that `selfhost/src/own/full_copy` splits: the mark of each row, and the
//! recognized memory helpers.

mod append;
pub mod sink;
pub use append::{Append, Target};

/// What a row of a generated concatenation does. The checker marks the rows
/// (`hd_check`), and hd splits the concatenation (`selfhost/src/own/full_copy`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Piece {
    Other = 0,
    Empty,
    Finish,
    TextWidth,
    Allocate,
    Address,
    Text,
    Scalar,
    Width,
}
