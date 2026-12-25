//! Checked evidence abstraction/application, following GHC's WpEvLam/WpEvApp
//! and superclass selectors (GHC/Tc/Types/Evidence.hs). Unlike GHC's direct
//! dictionary arguments, hd packs dictionaries in a counted flat context.

use crate::module::Val;

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RowEntry {
    pub required: i64,
    pub supplier: i64,
    pub projection: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RowAdapter {
    /// Environment first, context last, exactly the function-value ABI.
    pub params: Vec<Val>,
    pub results: Vec<Val>,
    pub entries: Vec<RowEntry>,
    pub open: bool,
    /// Constant-code specialization keeps the original environment directly.
    pub code: Option<hd_base::Hash128>,
}
