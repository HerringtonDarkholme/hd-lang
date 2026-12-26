//! The layouts of types, which the optimizer's stage says (`Stage.layouts` of
//! `selfhost/src/program/job.hd`): what a link needs of a static slot, and
//! what a development view shows of a struct.
//!
//! Cost: one job for all the types of one ask.

use std::cell::RefCell;

use hd_base::wire::Reader;
use hd_base::{HashMap, NotImplemented, Stage, StageResult};
use hd_types::Ty;

use super::Env;
use super::collect_stage::Given;
use super::opt_stage::{LAYOUTS, Made};
use super::table_stage::OfLink;

/// Bytes of a value with values that no value of its type has: the unsigned
/// scalar at `offset` holds only `start..=end`, which wraps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Niche {
    pub offset: u32,
    pub bytes: u8,
    pub start: u64,
    pub end: u64,
}

/// A concrete type's whole layout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeLayout {
    /// Whether an object of it can be on a cycle.
    pub cycle_capable: bool,
    pub name: String,
    pub at: Place,
    /// A struct's fields, and those inside each, in declaration order.
    pub fields: Vec<FieldLayout>,
}

/// What a value takes in memory, and what lies in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub size: u32,
    pub align: u32,
    /// The offset of each reference it holds, and whether only some variants
    /// of its enums hold it.
    pub counted: Vec<(u32, bool)>,
    /// The largest niche.
    pub niche: Option<Niche>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldLayout {
    pub path: String,
    pub ty: String,
    pub offset: u32,
    pub at: Place,
}

impl Env<'_> {
    /// The size and alignment of a value of each of `types`; `None` for one
    /// that is too large for a value.
    pub(super) fn sizes(&self, types: &[Ty]) -> StageResult<Vec<Option<(u32, u32)>>> {
        self.layouts(types, false, |r| (r.u32(), r.u32()))
    }

    /// The whole layout of each of `types`.
    #[cfg(feature = "fixtures")]
    pub(super) fn type_layouts(&self, types: &[Ty]) -> StageResult<Vec<TypeLayout>> {
        let layouts = self.layouts(types, true, |r| TypeLayout {
            cycle_capable: r.u8() != 0,
            name: r.str().to_owned(),
            at: place(r),
            fields: (0..r.count())
                .map(|_| FieldLayout {
                    path: r.str().to_owned(),
                    ty: r.str().to_owned(),
                    offset: r.u32(),
                    at: place(r),
                })
                .collect(),
        })?;
        let shown = |ty| hd_mono::shown_type(&self.run.pool, self, ty);
        (types.iter().zip(layouts))
            .map(|(&ty, layout)| layout.ok_or_else(|| hd_mono::held::too_large(&shown(ty))))
            .collect()
    }

    /// What `read` reads of each of `types`.
    fn layouts<T>(
        &self,
        types: &[Ty],
        whole: bool,
        read: impl Fn(&mut Reader<'_>) -> T,
    ) -> StageResult<Vec<Option<T>>> {
        if types.is_empty() {
            return Ok(Vec::new());
        }
        let link = OfLink {
            written: None,
            units: None,
            c: &HashMap::default(),
            given: RefCell::<Given>::default(),
        };
        let made = self.talk(
            |w| {
                w.u8(LAYOUTS);
                w.u8(u8::from(whole));
                let named = self.rows(w, |rows| {
                    rows.count(types.len());
                    types.iter().try_for_each(|&t| rows.ty(t))
                });
                named.ok_or_else(|| "a type has no wire form".to_owned())
            },
            &mut |request, notes, told| self.link_answer(request, notes, told, &link),
            |r, _, _| {
                Some(
                    types
                        .iter()
                        .map(|_| (r.u8() != 0).then(|| read(r)))
                        .collect(),
                )
            },
        );
        match made {
            Ok(Made::Done(done)) => Ok(done),
            Ok(Made::Refused(why)) | Err(why) => Err(NotImplemented::bug(
                Stage::Emit,
                format!("the `opt` stage did not lay types out: {why}"),
            )),
        }
    }
}

#[cfg(feature = "fixtures")]
fn place(r: &mut Reader<'_>) -> Place {
    Place {
        size: r.u32(),
        align: r.u32(),
        counted: (0..r.count()).map(|_| (r.u32(), r.u8() != 0)).collect(),
        niche: (r.u8() != 0).then(|| Niche {
            offset: r.u32(),
            bytes: r.u8(),
            start: r.u64(),
            end: r.u64(),
        }),
    }
}
