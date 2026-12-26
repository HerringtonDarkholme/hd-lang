//! What a count shim is asked for by: the retain or the release of a value of
//! one type, as the emitter written in hd makes it (`pkg.layout.shims`,
//! `pkg.emit.count`).

/// Which count a shim states.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Shim {
    Retain,
    Release,
    /// The release of a value in a cell, under the drop slots after it
    /// (`selfhost/src/own/elaborate.hd`).
    CellDrop,
}

/// Which of a value's counted parts a shim counts. A function value's
/// input whose `Drop` ownership the callee takes splits them: the thin counted references, lent (`Thin`),
/// and every other part, hooks included, transferred (`Rest`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Portion {
    #[default]
    All,
    Thin,
    Rest,
}
