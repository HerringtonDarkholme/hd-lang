//! The bodies of a `check` entry (`selfhost/src/check/kept.hd`), and the text
//! of those that a run prints.

use hd_base::wire::Reader;
use hd_base::{BuildProfile, DefId, HashMap};
use hd_iface::{Item, ItemData};
use hd_types::Ty;

use crate::{Run, lock, tir_view};

impl Run<'_> {
    /// Keeps the rendered text of each body that the run asks for, of a module
    /// whose entry has `sections` and, with an error, the bodies `whole`. A field's name is with its type, one of the module's own or of
    /// an interface.
    pub(crate) fn note_tir(&self, sections: &[&[u8]], whole: Option<(&[u8], &[u8])>) {
        let names = self.names();
        let own = (sections.get(2))
            .and_then(|items| hd_iface::decode_items(&names, items))
            .map_or_default(|(items, _)| items);
        let own: HashMap<DefId, &Item> = own.iter().map(|item| (item.def, item)).collect();
        let field_names = |t: Ty, k: u32| -> Option<(String, Ty)> {
            let (def, types) = names.pool.adt(t)?;
            let item = own.get(&def).copied().or_else(|| {
                let module = self.item_module(def)?;
                self.iface_of(self.table.modules[module.idx()].unit)?
                    .item(def)
            })?;
            let ItemData::Struct(fields, _) = &item.data else {
                return None;
            };
            let field = fields.get(k as usize)?;
            let args = names.pool.list_items(types);
            let ty = names.pool.subst_owner(field.ty, def, args);
            Some((names.text(field.name).to_owned(), ty))
        };
        let whole = whole.unwrap_or((sections[3], sections[7]));
        for (path, bytes) in bodies(whole, self.build_profile) {
            // A body with an error has none.
            if !bytes.is_empty() && self.renders_tir(&path) {
                let text = tir_view::text(&names, bytes, &[], &field_names);
                lock(&self.tir_text).insert(path, text);
            }
        }
    }
}

/// The bodies of a `check` entry that a program of the build profile `profile`
/// may have, each with its path and its stored form. `frames` has a row for
/// each (`selfhost/src/check/frames.hd`), with its profile's flag where it is
/// one of a configured pair.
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
        let bytes = r.blob();
        let path = rows.str().to_owned();
        rows.str();
        let other = match profile {
            BuildProfile::Checked => 4,
            BuildProfile::Release => 2,
        };
        let left_out = rows.u8() & other != 0;
        for _ in 0..rows.count() {
            rows.u32();
            rows.str();
        }
        rows.blob();
        if !left_out {
            out.push((path, bytes));
        }
    }
    out
}
