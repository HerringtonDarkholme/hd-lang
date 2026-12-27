//! A body's text for the `tir` and `own` views of the tests
//! ([`crate::Host::render_tir`]). A program in hd prints it
//! (`selfhost/src/bin/tir_view_stage.hd`), which only a test build has; the
//! driver gives the declarations that name its fields.

use crate::iface::Names;
use hd_base::DefId;

/// Whether this build prints bodies.
pub(crate) const PRINTS: bool = cfg!(all(feature = "fixtures", feature = "testing"));

/// The section of items that has a declaration.
pub(crate) type Sections<'a> = dyn Fn(DefId) -> Option<&'a [u8]> + 'a;

/// The text of the body whose wire form ends `body`, after the rows of its deep
/// types (`Run::tell_deep`), or why there is none, with
/// each function value that a call may keep past itself: `kept` has the call
/// and the value.
#[cfg(all(feature = "fixtures", feature = "testing"))]
pub(crate) fn text(
    names: &Names<'_>,
    body: &[u8],
    kept: &[(u32, u32)],
    sections: &Sections<'_>,
) -> String {
    let mut job = hd_base::wire::Writer::default();
    job.len_of(kept);
    for &(call, value) in kept {
        job.u32(call);
        job.u32(value);
    }
    job.bytes.extend_from_slice(body);
    hd_stages::testing::tir_view(job.bytes, &mut |asked| {
        answered(names, asked, sections).unwrap_or_default()
    })
    .unwrap_or_else(|why| format!("no view of this body: {why}\n"))
}

/// The text of a body in a build that prints none ([`PRINTS`]).
#[cfg(not(all(feature = "fixtures", feature = "testing")))]
pub(crate) fn text(_: &Names<'_>, _: &[u8], _: &[(u32, u32)], _: &Sections<'_>) -> String {
    String::new()
}

/// The section of each definition that `asked` lists, and the names of its type
/// parameters.
#[cfg(all(feature = "fixtures", feature = "testing"))]
fn answered(names: &Names<'_>, asked: &[u8], sections: &Sections<'_>) -> Option<Vec<u8>> {
    use hd_base::wire::{Reader, Writer};

    let mut r = Reader::new(asked);
    let tables = hd_types::wire::Tables::read(&mut r, names.pool, names.paths, names.syms)?;
    let mut out = Writer::default();
    for _ in 0..r.count() {
        out.blob(sections(tables.def(r.u32())?).unwrap_or_default());
    }
    for _ in 0..r.count() {
        let owner = tables.def(r.u32())?;
        out.str(&names.param_name(owner, u16::try_from(r.u32()).ok()?));
    }
    r.ok().then_some(out.bytes)
}
