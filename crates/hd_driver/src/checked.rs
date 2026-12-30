//! The bodies of a `check` entry (`selfhost/src/check/kept.hd`), and the text
//! of those that a run prints.

use std::sync::Arc;

use crate::iface::Items;
use hd_base::wire::Reader;
use hd_base::{BuildProfile, DefId};

use crate::front::runs_in;
use crate::{Run, lock, tir_view};

impl Run<'_> {
    /// Keeps the rendered text of each body that the run asks for, of a module
    /// whose entry has `sections` and, with an error, the bodies `whole`. A field's
    /// name is with its type, one of the module's own or of an interface.
    pub(crate) fn note_tir(&self, sections: &[&[u8]], whole: Option<(&[u8], &[u8])>) {
        let whole = whole.unwrap_or((sections[3], sections[7]));
        let bodies = bodies(whole, self.build_profile);
        let asked = |(path, bytes): &(String, &[u8])| {
            // A body with an error has none.
            !bytes.is_empty() && self.renders_tir(path)
        };
        let bodies: Vec<_> = bodies.into_iter().filter(asked).collect();
        if bodies.is_empty() {
            return;
        }
        let names = &self.paths;
        let own = sections.get(2).copied().unwrap_or_default();
        let index = Items::read(names, Arc::from(own), 0..own.len()).unwrap_or_default();
        let section = |def: DefId| {
            if index.rows().iter().any(|row| row.def == def) {
                return Some(own);
            }
            let module = self.item_module(def)?;
            let unit = self.table.modules[module.idx()].unit;
            Some(&*self.held(unit)?.sections[0])
        };
        for (path, bytes) in bodies {
            // A checked body names no deep type by hash, so no rows come first.
            let bytes = [&[0; 4][..], bytes].concat();
            let text = tir_view::text(names, &bytes, &[], &section, &|_| Vec::new());
            lock(&self.tir_text).insert(path, text);
        }
    }
}

/// The bodies of a `check` entry that a program of the build profile `profile`
/// may have, each with its path and its stored form. `frames` has a row for
/// each (`selfhost/src/check/frames.hd`).
pub(crate) fn bodies<'b>(
    (bodies, frames): (&'b [u8], &[u8]),
    profile: BuildProfile,
) -> Vec<(String, &'b [u8])> {
    let mut r = Reader::new(bodies);
    let mut rows = Reader::new(frames);
    rows.count();
    let mut out = Vec::new();
    for _ in 0..r.count() {
        r.hash();
        let of = r.u8();
        let bytes = r.blob();
        let path = rows.str().to_owned();
        rows.str();
        rows.u8();
        for _ in 0..rows.count() {
            rows.u32();
            rows.str();
        }
        rows.blob();
        if runs_in(of, profile) {
            out.push((path, bytes));
        }
    }
    out
}
