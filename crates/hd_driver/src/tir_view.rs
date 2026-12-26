//! A body's text for the `tir` and `own` views of the tests
//! ([`crate::Host::render_tir`]). A program in hd prints it
//! (`selfhost/src/bin/tir_view_stage.hd`), which only a test build has; the
//! driver says what a field is called.

use hd_iface::Names;
use hd_types::Ty;

/// Whether this build prints bodies.
pub(crate) const PRINTS: bool = cfg!(all(feature = "fixtures", feature = "testing"));

/// The name and type of field `k` of a value of type `t`, when `t` has named
/// fields.
pub(crate) type FieldNames<'a> = dyn Fn(Ty, u32) -> Option<(String, Ty)> + 'a;

/// The text of the body whose wire form is `body`, or why there is none, with
/// each function value that a call may keep past itself: `kept` has the call
/// and the value.
#[cfg(all(feature = "fixtures", feature = "testing"))]
pub(crate) fn text(
    names: &Names<'_>,
    body: &[u8],
    kept: &[(u32, u32)],
    fields: &FieldNames<'_>,
) -> String {
    let mut job = hd_base::wire::Writer::default();
    job.len_of(kept);
    for &(call, value) in kept {
        job.u32(call);
        job.u32(value);
    }
    job.bytes.extend_from_slice(body);
    hd_stages::testing::tir_view(job.bytes, &mut |asked| {
        answered(names, asked, fields).unwrap_or_default()
    })
    .unwrap_or_else(|why| format!("no view of this body: {why}\n"))
}

/// The text of a body in a build that prints none ([`PRINTS`]).
#[cfg(not(all(feature = "fixtures", feature = "testing")))]
pub(crate) fn text(_: &Names<'_>, _: &[u8], _: &[(u32, u32)], _: &FieldNames<'_>) -> String {
    String::new()
}

/// The names and types of the fields that `asked` lists, and the names of its
/// type parameters.
#[cfg(all(feature = "fixtures", feature = "testing"))]
fn answered(names: &Names<'_>, asked: &[u8], fields: &FieldNames<'_>) -> Option<Vec<u8>> {
    use hd_base::wire::{Reader, Writer};
    use hd_types::wire::{TableWriter, Tables};

    let mut r = Reader::new(asked);
    let tables = Tables::read(&mut r, names.pool, names.paths, names.syms)?;
    let mut told = TableWriter::new(names.pool, names.paths, names.syms);
    let mut rows = Writer::default();
    for _ in 0..r.count() {
        let of = tables.ty(r.u32())?;
        match fields(of, r.u32()) {
            Some((name, ty)) => {
                rows.u8(1);
                rows.str(&name);
                rows.u32(told.ty(ty).ok()?);
            }
            None => rows.u8(0),
        }
    }
    for _ in 0..r.count() {
        let owner = tables.def(r.u32())?;
        rows.str(&names.param_name(owner, u16::try_from(r.u32()).ok()?));
    }
    let mut out = Writer::default();
    told.write(&mut out);
    out.bytes.append(&mut rows.bytes);
    r.ok().then_some(out.bytes)
}
