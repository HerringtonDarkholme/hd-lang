//! A body's text for the `tir` and `own` views of the tests
//! ([`crate::Host::render_tir`]). A program in hd prints it
//! (`selfhost/src/bin/tir_view_stage.hd`), which only a test build has; the
//! driver gives the declarations that name its fields and any deep type rows
//! it asks for.

use crate::paths::PathTable;
use hd_base::{DefId, Hash128};

/// Whether this build prints bodies.
pub(crate) const PRINTS: bool = cfg!(all(feature = "fixtures", feature = "testing"));

/// The section of items that has a declaration.
pub(crate) type Sections<'a> = dyn Fn(DefId) -> Option<&'a [u8]> + 'a;

/// Lookup of a deep type row by its content hash.
pub(crate) type DeepLookup<'a> = dyn Fn(Hash128) -> Vec<u8> + 'a;

/// The text of the body whose wire form ends `body` (after a zero deep-row
/// count), or why there is none, with each function value that a call may keep
/// past itself: `kept` has the call and the value.
#[cfg(all(feature = "fixtures", feature = "testing"))]
pub(crate) fn text(
    paths: &PathTable,
    body: &[u8],
    kept: &[(u32, u32)],
    sections: &Sections<'_>,
    deep: &DeepLookup<'_>,
) -> String {
    let mut job = hd_base::wire::Writer::default();
    job.len_of(kept);
    for &(call, value) in kept {
        job.u32(call);
        job.u32(value);
    }
    job.bytes.extend_from_slice(body);
    hd_stages::testing::tir_view(job.bytes, &mut |asked| {
        answered(paths, asked, sections, deep).unwrap_or_default()
    })
    .unwrap_or_else(|why| format!("no view of this body: {why}\n"))
}

/// The text of a body in a build that prints none ([`PRINTS`]).
#[cfg(not(all(feature = "fixtures", feature = "testing")))]
pub(crate) fn text(
    _: &PathTable,
    _: &[u8],
    _: &[(u32, u32)],
    _: &Sections<'_>,
    _: &DeepLookup<'_>,
) -> String {
    String::new()
}

/// Tag `0`: the section of each definition `asked` lists.
/// Tag `1`: a deep type row by its 16-byte content hash.
#[cfg(all(feature = "fixtures", feature = "testing"))]
fn answered(
    paths: &PathTable,
    asked: &[u8],
    sections: &Sections<'_>,
    deep: &DeepLookup<'_>,
) -> Option<Vec<u8>> {
    use hd_base::wire::{Reader, Writer};

    let mut r = Reader::new(asked);
    match r.u8() {
        1 => {
            let hash = r.hash();
            r.ok().then(|| deep(hash))
        }
        0 => {
            let tables = crate::tables::Tables::read(&mut r, paths)?;
            let mut out = Writer::default();
            for _ in 0..r.count() {
                out.blob(sections(tables.def(r.u32())?).unwrap_or_default());
            }
            r.ok().then_some(out.bytes)
        }
        _ => None,
    }
}
