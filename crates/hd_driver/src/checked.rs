//! The bodies of a `check` entry (`selfhost/src/check/kept.hd`), and the text
//! of those that a run prints.

use hd_base::BuildProfile;
use hd_base::Hash128;
use hd_base::StableHasher;
use hd_base::wire::Reader;

use crate::front::runs_in;
use crate::{Run, lock, tir_view};

pub(crate) fn child_path_hash(parent: Hash128, kind: u8, seg: &str) -> Hash128 {
    let mut h = StableHasher::new("path");
    h.hash(parent);
    h.u8(kind);
    h.str(seg);
    h.finish()
}

pub(crate) fn module_path_hash(module: &str) -> Hash128 {
    let mut segs = module.split('.');
    let mut h = child_path_hash(Hash128(0), 0, segs.next().unwrap_or(""));
    for seg in segs {
        h = child_path_hash(h, 1, seg);
    }
    h
}

impl Run<'_> {
    /// Keeps the rendered text of each body that the run asks for, of a module
    /// `m` whose entry has `sections` and, with an error, the bodies `whole`. A
    /// field's name is with its type, one of the module's own or of an interface.
    pub(crate) fn note_tir(&self, m: usize, sections: &[&[u8]], whole: Option<(&[u8], &[u8])>) {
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
        let own = sections.get(2).copied().unwrap_or_default();
        let own_mod_hash = module_path_hash(&self.table.modules[m].path);
        let section = |mod_hash: Hash128| {
            if mod_hash == own_mod_hash {
                return Some(own);
            }
            let module = self.module_by_hash.get(&mod_hash).copied()?;
            let unit = self.table.modules[module.idx()].unit;
            Some(&*self.held(unit)?.sections[0])
        };
        for (path, bytes) in bodies {
            // A checked body names no deep type by hash, so no rows come first.
            let bytes = [&[0; 4][..], bytes].concat();
            let text = tir_view::text(&bytes, &[], &section, &|_| Vec::new());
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
