//! Why each count operation stands (`docs/compiler/ownership.md#ownership-per-instance`,
//! "The One Place Each Count Is Decided"), as the emitter names it in a
//! checked build's or a test's unit: a `Drop` carries its reason in its data
//! word b, and a copy's follows from the statement
//! (`selfhost/src/own/copy_reasons.hd`). Where the passes compute no fact behind
//! a count, it is `Conservative`, naming the site that placed it.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Reason {
    /// A use consumes the value, which is lent or used again later.
    Stored,
    /// The value is read from a place a write may change while it lives.
    SecondOwner,
    /// The value is owned and its last use on this path lends, or it has
    /// none.
    LastUse,
    /// A store replaces an owned value in a place not known to be empty.
    Overwritten,
    /// A suspension point is cancelled while the value is live across it.
    Cancelled,
    /// A reference through a `*T` outlives its expression.
    PointerLoan,
    /// The `&dyn` data count (#1354), a suspension's counted reference
    /// (#1355).
    ByDesign,
    /// No fact was computed: the site that placed the count.
    Conservative(&'static str),
}

impl std::fmt::Display for Reason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Reason::Stored => "stored",
            Reason::SecondOwner => "second owner",
            Reason::LastUse => "last use",
            Reason::Overwritten => "overwritten",
            Reason::Cancelled => "cancelled",
            Reason::PointerLoan => "pointer loan",
            Reason::ByDesign => "by design",
            Reason::Conservative(site) => return write!(f, "conservative: {site}"),
        })
    }
}
