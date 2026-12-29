//! The driver's side of the questions about one unit that it asks the front
//! stage (`docs/compiler/resolution.md` §4.13), and what the stage reads of an
//! interface. A job names a unit and its modules by their places in the project
//! (`Run::project`). The interfaces and the parses that it reads follow on
//! demand, since a unit reads a few of the interfaces its closure holds; rustc's
//! query calls are such a boundary too.

use std::sync::Arc;

use crate::paths::PathTable;
use crate::tables::Tables;
use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, Hash128};

use crate::front::graph::HeldIface;

/// The name a stage holds a file's parse under for one run: its text's
/// hash, since a parse is a function of the text alone, so two modules of
/// one text have one parse.
pub(crate) fn file_key(source: Hash128) -> String {
    format!("{:032x}", source.0)
}

/// The job for the template member steps of module `module` in `unit`
/// (`read_line` of `selfhost/src/resolve/job.hd`).
pub(crate) fn plans_job(unit: usize, module: usize) -> Vec<u8> {
    format!("goal plans {unit} 0 {module}").into_bytes()
}

/// What the stage reads of the unit's dependency `iface`: the item blob,
/// the names no export gives, the unit's modules and its deep hash.
/// cost: O(the blob), copied once here and once into the stage.
pub(crate) fn dependency(iface: &HeldIface, modules: &[&str]) -> Vec<u8> {
    let [blob, _, _, private, looped, uses, ..] = &iface.sections[..] else {
        // ruled out: an interface is held with every section.
        return Vec::new();
    };
    let mut w = Writer::default();
    w.blob(blob);
    for rows in [&**private, &**looped, &*iface.broken, &**uses] {
        w.bytes.extend_from_slice(rows);
    }
    w.len_of(modules);
    for m in modules {
        w.str(m);
    }
    w.hash(iface.deep);
    w.bytes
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
