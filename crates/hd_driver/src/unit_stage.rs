//! What `selfhost.rs` reads of a unit's parse keys and template member plans.

use std::sync::Arc;

use crate::paths::PathTable;
use crate::tables::Tables;
use hd_base::wire::Reader;
use hd_base::{DefId, Hash128};

/// The name a stage holds a file's parse under for one run: its text's
/// hash, since a parse is a function of the text alone, so two modules of
/// one text have one parse.
pub(crate) fn file_key(source: Hash128) -> String {
    format!("{:032x}", source.0)
}

/// A template with its member steps, as the solver of another stage reads them
/// (`selfhost/src/types/impl_rows.hd`).
pub(crate) type TemplatePlan = (DefId, Arc<[u8]>);

/// The member steps of each template of a module whose plan is known
/// (`encode_plans` of `selfhost/src/check/plans.hd`), or `None` when they do
/// not read.
pub(crate) fn plans(paths: &PathTable, bytes: &[u8]) -> Option<Vec<TemplatePlan>> {
    let mut r = Reader::new(bytes);
    let tables = Tables::read(&mut r, paths)?;
    let mut out = Vec::new();
    for _ in 0..r.count() {
        out.push((tables.def(r.u32())?, r.blob().into()));
    }
    (r.ok() && r.at_end()).then_some(out)
}
