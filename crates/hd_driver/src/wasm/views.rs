//! What development tools read of the counts in a module's functions.

/// One actual count/free operation, attributed to source by the existing map.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CountOperation {
    pub offset: u32,
    pub origin: Option<u32>,
    pub action: CountAction,
    /// A source type or a named runtime object, never a Wasm local index.
    pub subject: String,
    /// Why the operation stands.
    pub reason: crate::tir::own::Reason,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CountAction {
    Retain,
    Release,
    Free,
}

impl CountAction {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Retain => "retain",
            Self::Release => "release",
            Self::Free => "free",
        }
    }
}
