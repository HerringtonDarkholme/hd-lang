//! The forms the front half's entries are stored in.

use std::ops::Range;

use super::{BuildProfile, Hash128, InitRun, Reader, Writer};

/// Reads the runs of an `order` job (`selfhost/src/check/together.hd`): one list
/// per module cycle of the unit.
pub(crate) fn decode_runs(b: &[u8]) -> Option<Vec<Vec<InitRun>>> {
    let mut r = Reader::new(b);
    let cycles = (0..r.count())
        .map(|_| {
            (0..r.count())
                .map(|_| {
                    let module = r.str().to_owned();
                    let start = r.u32();
                    let _end = r.u32();
                    InitRun {
                        module,
                        start,
                        insts: r.u32()..r.u32(),
                    }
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

/// Each TIR body of a `check` entry that a program of the build profile
/// `profile` may have: its item's path hash, and where its wire bytes are in the
/// entry. Decodes no body; `None` when the entry is malformed.
pub(crate) fn body_index(
    entry: &[u8],
    profile: BuildProfile,
) -> Option<Vec<(Hash128, Range<usize>)>> {
    let section = section_at(entry, 3)?;
    let mut r = Reader::new(entry.get(section.clone())?);
    let mut out = Vec::new();
    for _ in 0..r.count() {
        let (item, of) = (r.hash(), r.u8());
        let bytes = r.blob();
        let end = section.start + r.pos();
        if runs_in(of, profile) {
            out.push((item, end - bytes.len()..end));
        }
    }
    r.ok().then_some(out)
}

/// Whether a program of the build profile `profile` may have a body whose flag
/// is `of`: 0, or for one of a configured pair its own profile's
/// (`profile_flag` of `selfhost/src/check/kept.hd`).
pub(crate) const fn runs_in(of: u8, profile: BuildProfile) -> bool {
    let own = match profile {
        BuildProfile::Checked => 2,
        BuildProfile::Release => 4,
    };
    of == 0 || of == own
}

/// Where a check entry's items section lies in the entry.
pub(crate) fn item_section(entry: &[u8]) -> Option<Range<usize>> {
    section_at(entry, 2)
}

fn section_at(entry: &[u8], number: usize) -> Option<Range<usize>> {
    let bytes = *split_sections(entry)?.get(number)?;
    let start = bytes.as_ptr() as usize - entry.as_ptr() as usize;
    Some(start..start + bytes.len())
}

pub(crate) fn split_sections(bytes: &[u8]) -> Option<Vec<&[u8]>> {
    let mut r = Reader::new(bytes);
    let n = r.count();
    let v: Vec<&[u8]> = (0..n).map(|_| r.blob()).collect();
    r.ok().then_some(v)
}
