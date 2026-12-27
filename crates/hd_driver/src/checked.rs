//! `Body(m)` (`crates/hd_tir/DESIGN.md` §4.13.1 "The Check Stage Frame"): what
//! hd's checker gave of a module, whose entry it made, and what the run reads
//! of it beside that entry: what an editor asks, and the text of the bodies
//! that it prints.

use hd_base::wire::Reader;
use hd_base::work::{Counter, add};
use hd_base::{BuildProfile, DefId, FileId, HashMap, NotImplemented, Span, Stage};
use hd_iface::{Item, ItemData};
use hd_types::Ty;

use crate::front::Found;
use crate::unit_stage::CheckedModule;
use crate::{Run, lock, tir_view, u32_of};

impl Run<'_> {
    /// What the check of module `m` gave, or `None` where it stopped, which is
    /// reported.
    pub(crate) fn check_module(&self, m: usize) -> Option<CheckedModule> {
        let given = match self.given(m).and_then(|given| self.settled(m, given)) {
            Err(e) if !e.bug && !e.out_of_fuel && e.limit.is_none() => {
                lock(&self.unsupported).insert(m, e);
                self.blocked(Stage::Body);
                return None;
            }
            given => self.stage(Stage::Body, given)?,
        };
        self.report_lock().body_ok += given.bodies as usize;
        add(Counter::StageBodies, u64::from(given.bodies));
        if let Some(told) = &given.told {
            let _ = self.told[m].set(told.clone());
        }
        if self.renders_module(m) {
            self.note_tir(&given);
        }
        Some(given)
    }

    /// `given`, unless the check of module `m` left a question open or found a
    /// bug of itself.
    fn settled(&self, m: usize, given: CheckedModule) -> Result<CheckedModule, NotImplemented> {
        // A question of a module with an error may owe itself to that.
        let e = if let Some(open) = given.open.first().filter(|_| !given.has_errors) {
            let (lo, hi) = open.at;
            let file = FileId::from_raw(u32_of(m));
            let what = format!("{}, in `{}`", open.why, open.of);
            NotImplemented::new(Stage::Body, what).at(Span { file, lo, hi })
        } else if let Some(why) = &given.broken {
            let what = format!("the ported `check` stage failed on {why}");
            NotImplemented::bug(Stage::Body, what)
        } else {
            return Ok(given);
        };
        // The module's errors stand beside the stop.
        if let Some(rows) = given.sections.first() {
            self.found(Found::Check, m, rows, given.has_errors);
        }
        Err(e)
    }

    /// Keeps the rendered text of each body of the module `given` that the run
    /// asks for. A field's name is with its type, one of the module's own or of
    /// an interface.
    fn note_tir(&self, given: &CheckedModule) {
        let names = self.names();
        let own = (given.sections.get(2))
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
        let whole = match &given.whole {
            Some([bodies, frames]) => (bodies.as_slice(), frames.as_slice()),
            None => (given.sections[3].as_slice(), given.sections[7].as_slice()),
        };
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
