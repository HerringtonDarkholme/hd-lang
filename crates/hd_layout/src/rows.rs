//! What the program answers about each type a layout reads, as rows: the
//! layout's whole input beside the type itself. A ported stage that lays
//! types out in another process image reads these rows instead of the
//! declarations (`selfhost/src/emit/layout.hd`, #3384), until the port
//! reads its own.

use hd_base::wire::Writer;
use hd_mono::ProgramEnv;
use hd_mono::layout::{StdKind, Vector};
use hd_types::{AdtId, InternPool, Ty, TyData};

/// What the program answered about one type: the type its newtypes strip
/// to, an enum's payloads, a struct's substituted fields and its kind.
#[derive(Clone, Debug)]
pub struct Row {
    pub ty: Ty,
    pub strip: Ty,
    /// [`flags`] bits.
    pub flags: u32,
    pub variants: Vec<Vec<Ty>>,
    pub fields: Vec<Ty>,
}

/// The bits of [`Row::flags`].
pub mod flags {
    /// A declared type whose std kind is `Suspend`.
    pub const SUSPEND: u32 = 1;
    /// A `std.simd` `Simd`.
    pub const SIMD: u32 = 2;
    /// A `std.simd` `Mask`.
    pub const MASK: u32 = 4;
    /// A declared type that implements `std.rt.Drop`.
    pub const DROP: u32 = 8;
    /// The A1 class reference (`hd_mono::is_class_ref`).
    pub const CLASS_REF: u32 = 16;
    /// An enum or a sum: [`super::Row::variants`] holds its payloads.
    pub const ENUM: u32 = 32;
    /// Reached only as a reference's target: its strip is its one answer.
    pub const SHALLOW: u32 = 64;
    /// A declared newtype: its one field is its value.
    pub const NEWTYPE: u32 = 1 << 7;
    /// How a function value takes an input of the type
    /// (`ProgramEnv::function_input`): the callee owns its counts, the
    /// native owner transfers, and it holds a thin reference.
    pub const INPUT_OWNED: u32 = 1 << 8;
    pub const INPUT_TRANSFER: u32 = 1 << 9;
    pub const INPUT_THIN: u32 = 1 << 10;
    /// A counted object of the type can be part of a reference cycle; a
    /// value of it can hold one; its release may reach its own glue again.
    /// The backend that asks for the rows answers these.
    pub const CYCLE_OBJECT: u32 = 1 << 11;
    pub const CYCLE_VALUE: u32 = 1 << 12;
    pub const RECURSIVE: u32 = 1 << 13;
    /// A declared struct held by its fields.
    pub const STRUCT: u32 = 1 << 14;
}

/// One type's answers, and the types they name that the layout reads
/// next: what it holds by value, and a reference's target, which it only
/// strips (`shallow`).
fn row(pool: &InternPool, env: &dyn ProgramEnv, t: Ty, shallow: bool) -> (Row, Vec<(Ty, bool)>) {
    let strip = crate::strip_newtype(pool, env, t);
    let mut next = vec![(strip, shallow)];
    let mut row = Row {
        ty: t,
        strip,
        flags: if shallow { flags::SHALLOW } else { 0 },
        variants: Vec::new(),
        fields: Vec::new(),
    };
    if hd_mono::is_class_ref(pool, t) {
        row.flags |= flags::CLASS_REF;
    }
    if shallow {
        return (row, next);
    }
    // A reference's target is only stripped; a primitive, function, trait
    // value or parameter asks the program nothing more.
    if let TyData::Ref { inner, .. } = pool.get(t) {
        next.push((inner, true));
    }
    let input = env.function_input(t);
    for (on, bit) in [
        (
            input.mode == hd_tir::own::ParameterMode::Owned,
            flags::INPUT_OWNED,
        ),
        (input.transfer, flags::INPUT_TRANSFER),
        (input.thin, flags::INPUT_THIN),
    ] {
        row.flags |= if on { bit } else { 0 };
    }
    if let TyData::Adt(id, args) = pool.get(t) {
        if let AdtId::Declared(def) = id {
            if env.std_kind(def) == StdKind::Suspend {
                row.flags |= flags::SUSPEND;
            }
            match env.vector(def) {
                Some(Vector::Simd) => row.flags |= flags::SIMD,
                Some(Vector::Mask) => row.flags |= flags::MASK,
                None => {}
            }
            if env.newtype_base(def).is_some() {
                row.flags |= flags::NEWTYPE;
            }
            if env.has_drop(def) {
                row.flags |= flags::DROP;
            }
        }
        // A std kind's or a vector's parts are not laid out.
        let plain = id
            .get()
            .is_none_or(|d| env.std_kind(d) == StdKind::Other && env.vector(d).is_none());
        if plain {
            if let Some(vs) = hd_mono::layout::enum_variants(pool, env, id, args) {
                row.flags |= flags::ENUM;
                row.variants = vs;
            } else {
                row.fields = hd_mono::layout::product_fields(pool, env, id, args);
            }
        }
        if plain && id.get().is_some_and(|d| env.is_struct(d)) {
            row.flags |= flags::STRUCT;
        }
        next.extend(row.variants.iter().flatten().map(|&f| (f, false)));
        next.extend(row.fields.iter().map(|&f| (f, false)));
    }
    (row, next)
}

/// The rows of `seeds` and of every type they are made of. Cost: each
/// type's answers once, shallow once at most before that; a work list,
/// so no native recursion follows a type's depth.
pub fn rows(
    pool: &InternPool,
    env: &dyn ProgramEnv,
    seeds: impl DoubleEndedIterator<Item = Ty>,
) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut seen: hd_base::HashMap<Ty, bool> = hd_base::HashMap::default();
    let mut work: Vec<(Ty, bool)> = seeds.rev().map(|t| (t, false)).collect();
    while let Some((t, shallow)) = work.pop() {
        // Seen deep, or seen shallow and asked shallow again.
        if seen
            .get(&t)
            .is_some_and(|&was_shallow| !was_shallow || shallow)
        {
            continue;
        }
        seen.insert(t, shallow);
        let (r, next) = row(pool, env, t, shallow);
        rows.push(r);
        work.extend(next.into_iter().rev());
    }
    rows
}

/// Writes `rows` to `w`, each type as `ty` numbers it; `None` when it
/// cannot number one. Cost: one word per row entry.
pub fn write(rows: &[Row], w: &mut Writer, ty: &mut dyn FnMut(Ty) -> Option<u32>) -> Option<()> {
    w.len_of(rows);
    for r in rows {
        w.u32(ty(r.ty)?);
        w.u32(ty(r.strip)?);
        w.u32(r.flags);
        w.len_of(&r.variants);
        for v in &r.variants {
            w.len_of(v);
            for &f in v {
                w.u32(ty(f)?);
            }
        }
        w.len_of(&r.fields);
        for &f in &r.fields {
            w.u32(ty(f)?);
        }
    }
    Some(())
}
