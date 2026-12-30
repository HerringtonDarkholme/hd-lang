//! The layouts of types, which the optimizer's stage says (`Stage.layouts` of
//! `selfhost/src/program/job.hd`), for a development view of a struct.
//!
//! Cost: linear in the decoded layout fields.

use hd_base::wire::Reader;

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

/// Decodes one `TypeLayout` written by `pkg.layout.shown.write_layout`.
pub(super) fn read_layout(bytes: &[u8]) -> Option<TypeLayout> {
    let mut r = Reader::new(bytes);
    let layout = TypeLayout {
        cycle_capable: r.u8() != 0,
        name: r.str().to_owned(),
        at: place(&mut r),
        fields: (0..r.count())
            .map(|_| FieldLayout {
                path: r.str().to_owned(),
                ty: r.str().to_owned(),
                offset: r.u32(),
                at: place(&mut r),
            })
            .collect(),
    };
    (r.ok() && r.at_end()).then_some(layout)
}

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
