//! A body's text for the `tir` and `own` views of the tests
//! ([`crate::Host::render_tir`]). A program in hd prints it
//! (`selfhost/src/bin/tir_view_stage.hd`), which only a test build has; the
//! driver gives the declarations that name its fields and any deep type rows
//! it asks for.

use hd_base::Hash128;

/// Whether this build prints bodies.
pub(crate) const PRINTS: bool = cfg!(all(feature = "fixtures", feature = "testing"));

/// The section of items of the module with stable path hash `Hash128`.
pub(crate) type Sections<'a> = dyn Fn(Hash128) -> Option<&'a [u8]> + 'a;

/// Lookup of a deep type row by its content hash.
pub(crate) type DeepLookup<'a> = dyn Fn(Hash128) -> Vec<u8> + 'a;

/// The text of the body whose wire form ends `body` (after a zero deep-row
/// count), or why there is none, with each function value that a call may keep
/// past itself: `kept` has the call and the value.
#[cfg(all(feature = "fixtures", feature = "testing"))]
pub(crate) fn text(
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
        answered(asked, sections, deep).unwrap_or_default()
    })
    .unwrap_or_else(|why| format!("no view of this body: {why}\n"))
}

/// The text of a body in a build that prints none ([`PRINTS`]).
#[cfg(not(all(feature = "fixtures", feature = "testing")))]
pub(crate) fn text(_: &[u8], _: &[(u32, u32)], _: &Sections<'_>, _: &DeepLookup<'_>) -> String {
    String::new()
}

/// Tag `0`: the section of each definition `asked` lists (looked up by its
/// declaring module's stable path hash, without a `PathTable`).
/// Tag `1`: a deep type row by its 16-byte content hash.
#[cfg(all(feature = "fixtures", feature = "testing"))]
fn answered(asked: &[u8], sections: &Sections<'_>, deep: &DeepLookup<'_>) -> Option<Vec<u8>> {
    use hd_base::wire::{Reader, Writer};

    let mut r = Reader::new(asked);
    match r.u8() {
        1 => {
            let hash = r.hash();
            r.ok().then(|| deep(hash))
        }
        0 => {
            let mod_hashes = crate::own::read_path_module_hashes(&mut r)?;
            crate::own::skip_syms_and_tys(&mut r)?;
            let mut out = Writer::default();
            for _ in 0..r.count() {
                let mh = *mod_hashes.get(r.u32() as usize)?;
                out.blob(sections(mh).unwrap_or_default());
            }
            r.ok().then_some(out.bytes)
        }
        _ => None,
    }
}
