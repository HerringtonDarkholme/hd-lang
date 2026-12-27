//! The wire form of the member steps of a tuple template, for the solver of a
//! stage in hd (`selfhost/src/types/impl_rows.hd` reads them). An id is a row
//! of the message's tables.

use hd_base::wire::Writer;

use crate::impls::{MemberOn, MemberStep};
use crate::wire::TableWriter;

/// Writes the member steps of a tuple template, or that it has no plan.
pub fn write_plan(
    steps: Option<&[MemberStep]>,
    tables: &mut TableWriter<'_>,
    w: &mut Writer,
) -> Option<()> {
    w.u8(u8::from(steps.is_some()));
    let steps = steps.unwrap_or(&[]);
    w.len_of(steps);
    for step in steps {
        w.u8(match step.on {
            MemberOn::Elements => 0,
            MemberOn::RestItem => 1,
            MemberOn::RestList => 2,
        });
        w.u32(tables.def(step.trait_));
        w.u32(tables.list(step.args).ok()?);
    }
    Some(())
}
