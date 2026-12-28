//! A module's initialization, as the driver stores it.

use crate::paths::PathTable;
use hd_base::DefId;

/// The hidden item `name` of `owner`: the `Init` body of a module, or a
/// default's value by its parameter or field.
#[must_use]
pub fn default_body_def(paths: &PathTable, owner: DefId, name: &str) -> DefId {
    paths.member(owner, crate::paths::PathKind::Hidden, name)
}
