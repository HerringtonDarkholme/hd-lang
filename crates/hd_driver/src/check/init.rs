//! A module's initialization, as the driver stores it.

use hd_base::DefId;
use hd_iface::Names;

/// The hidden item `name` of `owner`: the `Init` body of a module, or a
/// default's value by its parameter or field.
#[must_use]
pub fn default_body_def(names: &Names<'_>, owner: DefId, name: &str) -> DefId {
    names.member(owner, hd_intern::PathKind::Hidden, name)
}
