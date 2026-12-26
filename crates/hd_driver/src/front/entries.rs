//! The forms the front half's entries are stored in.

use super::{BuildProfile, Hash128, InitRun, Item, Names, Reader, Writer};

/// Reads the runs of an `order` job (`selfhost/src/check/together.hd`): one list
/// per module cycle of the unit.
pub(crate) fn decode_runs(b: &[u8]) -> Option<Vec<Vec<InitRun>>> {
    let mut r = Reader::new(b);
    let cycles = (0..r.count())
        .map(|_| {
            (0..r.count())
                .map(|_| InitRun {
                    module: r.str().to_owned(),
                    start: r.u32(),
                    end: r.u32(),
                    insts: r.u32()..r.u32(),
                })
                .collect()
        })
        .collect();
    r.ok().then_some(cycles)
}

/// Sections are kept joined (length-prefixed) as one `Arc`, so a slot
/// holds one allocation per module.
pub(crate) fn join_sections(sections: &[impl AsRef<[u8]>]) -> Vec<u8> {
    let mut w = Writer::default();
    w.len_of(sections);
    for s in sections {
        w.blob(s.as_ref());
    }
    w.bytes
}

/// Each TIR body of a `check` entry: its item's path hash, and where its
/// wire bytes are in the entry. Decodes no body; `None` when the entry is
/// malformed.
pub(crate) fn body_index(entry: &[u8]) -> Option<Vec<(Hash128, std::ops::Range<usize>)>> {
    let mut r = Reader::new(entry);
    let mut section = None;
    for i in 0..r.count() {
        let b = r.blob();
        if i == 3 {
            section = Some((r.pos() - b.len(), b));
            break;
        }
    }
    let (start, section) = section?;
    let mut r = Reader::new(section);
    let mut out = Vec::new();
    for _ in 0..r.count() {
        let item = r.hash();
        let bytes = r.blob();
        let end = start + r.pos();
        out.push((item, end - bytes.len()..end));
    }
    r.ok().then_some(out)
}

/// The profile-specific key of one checked configured body. Check entries
/// keep both keys; `Collect` aliases only the active one to `canonical`.
pub(crate) fn cfg_body_key(canonical: Hash128, profile: BuildProfile) -> Hash128 {
    let mut key = hd_base::StableHasher::new("cfg-body-v1");
    key.hash(canonical);
    key.str(profile.name());
    key.finish()
}

/// The canonical body keys owned by a configured callable: its function
/// body, parameter defaults, and function-facts body.
pub(crate) fn configured_body_keys(names: &Names<'_>, item: &Item) -> Vec<Hash128> {
    if !item.configured() {
        return Vec::new();
    }
    let mut defs = vec![item.def];
    if let Some(sig) = item.sig() {
        for ((name, _), has_default) in sig.params.iter().zip(&sig.defaults) {
            if *has_default {
                defs.push(crate::check::init::default_body_def(
                    names,
                    item.def,
                    names.text(*name),
                ));
            }
        }
    }
    if item.fn_attrs().is_some_and(|a| a.has_facts) {
        defs.push(names.member(item.def, hd_intern::PathKind::Hidden, "facts"));
    }
    defs.into_iter().map(|def| names.path_hash(def)).collect()
}

/// Where a check entry's items section lies in the entry.
pub(crate) fn item_section(entry: &[u8]) -> Option<std::ops::Range<usize>> {
    let bytes = *split_sections(entry)?.get(2)?;
    let start = bytes.as_ptr() as usize - entry.as_ptr() as usize;
    Some(start..start + bytes.len())
}

pub(crate) fn split_sections(bytes: &[u8]) -> Option<Vec<&[u8]>> {
    let mut r = Reader::new(bytes);
    let n = r.count();
    let v: Vec<&[u8]> = (0..n).map(|_| r.blob()).collect();
    r.ok().then_some(v)
}
