//! The forms the front half's entries are stored in.

use std::ops::Range;

use super::{BuildProfile, CacheSection, Hash128, InitRun, Reader};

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

/// Each TIR body of the bodies' section of a `check` entry that a program of the
/// build profile `profile` may have: its item's path hash, and where its wire
/// bytes are in the section's allocation. Decodes no body; `None` when the
/// section is malformed.
pub(crate) fn body_index(
    section: &CacheSection,
    profile: BuildProfile,
) -> Option<Vec<(Hash128, Range<usize>)>> {
    let mut r = Reader::new(section);
    let mut out = Vec::new();
    for _ in 0..r.count() {
        let (item, of) = (r.hash(), r.u8());
        let bytes = r.blob();
        let end = section.range.start + r.pos();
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
