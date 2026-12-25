//! Per-type count shims (step 4b of the backend-neutral TIR record (git history at 1586da9d4)):
//! the retain or the release of a value of one type, as a TIR body that a
//! backend lowers as it lowers any body. rustc's `drop_glue::<T>`
//! (`-Zdump-mir`) is the model: one body per type, a `switchInt` on the
//! discriminant, one `drop` per counted field, and a field of another
//! aggregate calling that type's glue. Swift's outlined copy and consume
//! (`$s..WOy`, `WOe`) flatten a loadable payload's references the same way
//! this flattens a product kept in values.
//!
//! The field rule: a part that is one counted address is a `Retain` or
//! `Release` statement; a product kept in values (at most [`INDIRECT`]
//! scalars) is counted in place, field by field; a sum or a value kept in
//! memory is a statement on the whole part, which the backend lowers as a
//! call of that type's own shim. So a shim is O(its own fields): a nested
//! enum is called, never copied into its owner.
//!
//! [`INDIRECT`]: crate::INDIRECT

use hd_base::{DefId, Hash128, HashMap, StableHasher};
use hd_types::AdtId;
use hd_types::{InternPool, Prim, Ty, TyData, TyList};

use crate::{
    Kind, ProgramEnv, StdKind, by_address, fat, kind, strip_newtype, tuple_members, value_parts,
    variants,
};
use hd_base::StageResult;

/// Which count a shim states.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Shim {
    Retain,
    Release,
    /// The release of a value in a cell, under the drop slots after it
    /// (`hd_tir::own::cell_drop`).
    CellDrop,
}

/// Which of a value's counted parts a shim counts. A function value's
/// input whose `Drop` ownership the callee takes (`OwnCx::function_input`,
/// `transfer`) splits them: the thin counted references, lent (`Thin`),
/// and every other part, hooks included, transferred (`Rest`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Portion {
    #[default]
    All,
    Thin,
    Rest,
}

/// Whether `kind`'s shim of `t` for `portion` takes the value by address
/// and counts it in place: a release that runs a `Drop` hook, which runs
/// on the object where it lives (Rust's `drop_in_place`), never on a copy;
/// and any count of a struct or tuple kept by address
/// ([`crate::by_address`]), whose parts of their own are counted where they
/// lie, so each type's shim is O(its own fields) (Swift's value witnesses).
/// A sum kept by address takes its values: its switch reads them. Such a
/// struct or tuple has a by-value form too, for a value in Wasm locals
/// ([`shim`]'s `by_value`).
#[must_use]
pub fn in_place(
    pool: &InternPool,
    env: &dyn ProgramEnv,
    t: Ty,
    kind: Shim,
    portion: Portion,
) -> bool {
    kind == Shim::Release && portion != Portion::Thin && hooked(pool, env, t, kind, portion)
        || crate::by_address(pool, env, t).unwrap_or(false)
}

/// Whether `kind`'s shim of `t` for `portion` runs `Drop` hooks.
#[must_use]
pub fn hooked(
    pool: &InternPool,
    env: &dyn ProgramEnv,
    t: Ty,
    kind: Shim,
    portion: Portion,
) -> bool {
    kind == Shim::Release && portion != Portion::Thin && crate::holds_drop(pool, env, t)
}

/// What counting a value of a type takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Count {
    /// Nothing: no counted part.
    None,
    /// One counted address, value `index` of the value's, `known` when it
    /// is a payload start: a statement, no shim. A null one counts nothing.
    Address { index: u32, known: bool },
    /// A product kept in values: its parts, in place.
    Parts,
    /// A sum, or a value kept in memory: its own shim.
    Call,
}

/// Per run and [`Portion`], each type's [`Count`] and shape, so
/// classifying a type reads each of its parts' answers once: O(own parts)
/// per type.
#[derive(Default)]
pub struct Counts {
    portion: Portion,
    of: HashMap<Ty, Count>,
    shapes: HashMap<Ty, Hash128>,
    /// The `canon` digest of each type with a hook, which its shape holds.
    canons: hd_mono::layout::CanonMemo,
}

impl Counts {
    /// Counts of `portion` of each type's counted parts.
    #[must_use]
    pub fn new(portion: Portion) -> Self {
        Counts {
            portion,
            ..Counts::default()
        }
    }

    /// One address leaf as this portion sees it: `thin` when a thin
    /// counted reference.
    fn leaf(&self, c: Count, thin: bool) -> Count {
        match (self.portion, thin) {
            (Portion::All, _) | (Portion::Thin, true) | (Portion::Rest, false) => c,
            _ => Count::None,
        }
    }

    /// What counting a value of `t` takes. A local reference counts
    /// nothing (`ref.count.local`).
    ///
    /// # Errors
    /// A type whose layout cannot be made.
    pub fn of(&mut self, pool: &InternPool, env: &dyn ProgramEnv, t: Ty) -> StageResult<Count> {
        if let Some(&c) = self.of.get(&t) {
            return Ok(c);
        }
        let s = strip_newtype(pool, env, t);
        let at = |index, known| self.leaf(Count::Address { index, known }, false);
        let c = match pool.get(s) {
            TyData::Prim(Prim::String) | TyData::TraitValue { .. } => at(0, false),
            // A function value is its closure object's address.
            TyData::Fn { .. } | TyData::Closure { .. } => at(0, true),
            TyData::Context(_) => at(0, true),
            TyData::Canon(_) if hd_mono::is_class_ref(pool, s) => at(0, false),
            TyData::Adt(AdtId::Product { .. }, _) => {
                self.product(pool, env, s, &tuple_members(pool, s))?
            }
            TyData::Ref { inner, counted, .. } => {
                let fat = fat(pool, env, inner);
                self.leaf(reference(fat, counted), !fat && counted)
            }
            TyData::Adt(AdtId::Declared(def), _) if env.std_kind(def) != StdKind::Other => {
                at(0, true)
            }
            TyData::Adt(def, args)
                if hd_mono::layout::enum_variants(pool, env, def, args).is_some() =>
            {
                self.sum(pool, env, s)?
            }
            TyData::Adt(..) => self.product(pool, env, s, &value_parts(pool, env, s))?,
            _ => Count::None,
        };
        // A value that holds a `Drop` hook has its own release shim, which
        // calls the hook before its fields' counts (`module.rt.drop.glue`).
        // A newtype's layers are values whatever its base is.
        let c = if self.portion != Portion::Thin
            && (s != t || value_kind(pool, env, s))
            && crate::holds_drop(pool, env, t)
        {
            Count::Call
        } else {
            c
        };
        self.of.insert(t, c);
        Ok(c)
    }

    /// `t`'s shape: its values, its [`Count`], and each counted part's
    /// position and shape (a sum's, with its discriminant). Types of one
    /// shape have one shim body, so they share one shim, as equal walks
    /// shared one helper. O(own parts) per type, each once a run.
    ///
    /// # Errors
    /// A type whose layout cannot be made.
    pub fn shape(
        &mut self,
        pool: &InternPool,
        env: &dyn ProgramEnv,
        t: Ty,
    ) -> StageResult<Hash128> {
        if let Some(&h) = self.shapes.get(&t) {
            return Ok(h);
        }
        let vals = crate::vals(pool, env, t)?;
        let mut h = StableHasher::new("count-shape");
        // ruled out: a hash input, not emitted code.
        // ast-grep-ignore: wasm-address-class
        h.u32(self.portion as u32);
        // A type with a hook has its own: its hook is its type's. Named by
        // its `canon` digest, not its number in this run's pool, so a
        // shim's key is the same in every build of the type (#2423).
        if crate::holds_drop(pool, env, t) {
            h.hash(hd_mono::layout::canon(
                pool,
                &|d| env.path_hash(d),
                &mut self.canons,
                t,
            ));
        }
        h.len(vals.len());
        for v in &vals {
            h.u8(val_byte(*v));
        }
        match self.of(pool, env, t)? {
            Count::None => h.u32(0),
            Count::Address { index, known } => {
                h.u32(1);
                h.u32(index);
                h.u32(u32::from(known));
                // The emitter counts one address two ways, and a shim
                // body is its parts' counts: under a null test for an
                // optional whose empty variant is the null address, else
                // plainly. Types that differ there share no shim, or the
                // first type to ask for one would decide every other's
                // body.
                h.u32(u32::from(variants(pool, env, t).is_some()));
            }
            c @ (Count::Parts | Count::Call) => {
                h.u32(if c == Count::Parts { 2 } else { 3 });
                let s = strip_newtype(pool, env, t);
                if let Some(vs) = variants(pool, env, s) {
                    let flat = crate::flat(pool, env, s)?;
                    hash_disc(flat.as_ref().map(|f| f.disc), &mut h);
                    for (v, fields) in (0u32..).zip(vs.iter()) {
                        for (k, &p) in (0u32..).zip(fields) {
                            if self.of(pool, env, p)? == Count::None {
                                continue;
                            }
                            let at = flat
                                .as_ref()
                                .and_then(|f| f.positions.get(v as usize)?.get(k as usize))
                                .map_or(&[][..], Vec::as_slice);
                            h.u32(v);
                            h.u32(k);
                            h.len(at.len());
                            for &slot in at {
                                h.u32(slot);
                            }
                            h.hash(self.shape(pool, env, p)?);
                        }
                    }
                } else {
                    let parts = match pool.get(s) {
                        TyData::Adt(AdtId::Product { .. }, _) => tuple_members(pool, s),
                        _ => value_parts(pool, env, s),
                    };
                    let (_, at) = crate::payload_mem(pool, env, &parts)?;
                    for (k, &p) in parts.iter().enumerate() {
                        if self.of(pool, env, p)? == Count::None {
                            continue;
                        }
                        h.u64(u64::try_from(at[k].first).unwrap_or(u64::MAX));
                        h.u32(at[k].offset);
                        h.hash(self.shape(pool, env, p)?);
                    }
                }
            }
        }
        let shape = h.finish();
        self.shapes.insert(t, shape);
        Ok(shape)
    }

    fn product(
        &mut self,
        pool: &InternPool,
        env: &dyn ProgramEnv,
        t: Ty,
        parts: &[Ty],
    ) -> StageResult<Count> {
        let mut counted = Vec::new();
        for (k, &p) in parts.iter().enumerate() {
            let c = self.of(pool, env, p)?;
            if c != Count::None {
                counted.push((k, c));
            }
        }
        if counted.is_empty() {
            return Ok(Count::None);
        }
        // One counted address is that address, at its field's first value,
        // as the walk's single leaf was, wherever the value is kept.
        if let &[(k, Count::Address { index, known })] = counted.as_slice() {
            let (_, at) = crate::payload_mem(pool, env, parts)?;
            let first = u32::try_from(at[k].first).unwrap_or(u32::MAX);
            return Ok(Count::Address {
                index: first + index,
                known,
            });
        }
        Ok(if by_address(pool, env, t)? {
            Count::Call
        } else {
            Count::Parts
        })
    }

    /// A sum with a counted variant has its own shim, but for an optional
    /// address whose empty variant is that address null (`*T?`,
    /// `string?`), which the address's count tests: it is that address.
    fn sum(&mut self, pool: &InternPool, env: &dyn ProgramEnv, t: Ty) -> StageResult<Count> {
        let vs = variants(pool, env, t).unwrap_or_default();
        let mut counted = Vec::new();
        for (v, fields) in (0u32..).zip(vs.iter()) {
            for &p in fields {
                let c = self.of(pool, env, p)?;
                if c != Count::None {
                    counted.push((v, p, c));
                }
            }
        }
        Ok(match counted.as_slice() {
            [] => Count::None,
            &[(v, p, Count::Address { index, known })] => {
                match one_variant(pool, env, t, v, p, index)? {
                    Some(index) => Count::Address { index, known },
                    None if vs.len() == 2 && null_niche(pool, env, t, v, p, index)? => {
                        Count::Address { index, known }
                    }
                    None => Count::Call,
                }
            }
            _ => Count::Call,
        })
    }
}

/// A value class as a shape hashes it: its number, the same in every build
/// and in the emitter written in hd (`selfhost/src/emit/count.hd`), which
/// std's `Hash` and `DefaultHasher` do not promise.
fn val_byte(v: crate::Val) -> u8 {
    // ruled out: `Val::index` is below 5.
    u8::try_from(v.index()).unwrap_or(u8::MAX)
}

/// Hashes how an enum's values say its variant into a shape.
fn hash_disc(disc: Option<crate::Disc>, h: &mut StableHasher) {
    let d = match disc {
        None => return h.u8(0),
        Some(crate::Disc::One(v)) => {
            h.u8(1);
            return h.u32(v);
        }
        Some(crate::Disc::Cell(d)) => d,
    };
    h.u8(2);
    h.u32(d.leaf.offset);
    h.u8(val_byte(d.leaf.val));
    h.u8(d.leaf.bytes);
    h.u8(u8::from(d.leaf.signed));
    h.u32(d.value);
    match d.enc {
        crate::Enc::Direct => h.u8(0),
        crate::Enc::Niche {
            untagged,
            first,
            last,
            start,
            bytes,
        } => {
            h.u8(1);
            for word in [untagged, first, last, start] {
                h.u32(word);
            }
            h.u8(bytes);
        }
    }
}

/// When `t` has one variant, `v`, whose values say it (`Disc::One`, as
/// `Result[T, never]`): the value of `t` that its field `p`'s value
/// `index` is.
fn one_variant(
    pool: &InternPool,
    env: &dyn ProgramEnv,
    t: Ty,
    v: u32,
    p: Ty,
    index: u32,
) -> StageResult<Option<u32>> {
    let Some(flat) = crate::flat(pool, env, t)? else {
        return Ok(None);
    };
    if flat.disc != crate::Disc::One(v) {
        return Ok(None);
    }
    let field =
        variants(pool, env, t).and_then(|vs| vs.get(v as usize)?.iter().position(|&f| f == p));
    Ok(field.and_then(|f| {
        flat.positions
            .get(v as usize)?
            .get(f)?
            .get(index as usize)
            .copied()
    }))
}

/// Whether two-variant `t`'s variant `v`, of the one field `p`, holds `p`'s
/// values as `t`'s own, and the other variant is `p`'s value `index` null:
/// a niche at that value, untagged for `v`, writing 0 for the other.
fn null_niche(
    pool: &InternPool,
    env: &dyn ProgramEnv,
    t: Ty,
    v: u32,
    p: Ty,
    index: u32,
) -> StageResult<bool> {
    let Some(flat) = crate::flat(pool, env, t)? else {
        return Ok(false);
    };
    let crate::Disc::Cell(d) = flat.disc else {
        return Ok(false);
    };
    let width = crate::vals(pool, env, p)?.len();
    let same = flat.positions.get(v as usize).is_some_and(|fields| {
        fields.len() == 1 && fields[0].iter().map(|&k| k as usize).eq(0..width)
    }) && crate::vals(pool, env, t)?.len() == width;
    Ok(same
        && d.value == index
        && matches!(d.enc, crate::Enc::Niche { untagged, .. } if untagged == v)
        && d.enc.is(1 - v) == crate::Is::Eq(0))
}

/// Whether `t`, stripped, is kept by value: a tuple, a union, or a struct
/// or enum that is not boxed.
fn value_kind(pool: &InternPool, env: &dyn ProgramEnv, t: Ty) -> bool {
    match pool.get(t) {
        TyData::Adt(AdtId::Sum | AdtId::Product { .. }, _) => true,
        TyData::Adt(AdtId::Declared(def), _) => {
            env.std_kind(def) == StdKind::Other && matches!(kind(pool, env, t), Kind::Value)
        }
        _ => false,
    }
}

/// A counted reference (`whole`) counts its target, a known payload start
/// when thin; a local one counts nothing (`ref.count.local`).
fn reference(fat: bool, whole: bool) -> Count {
    match (fat, whole) {
        (false, true) => Count::Address {
            index: 0,
            known: true,
        },
        (true, true) => Count::Address {
            index: 0,
            known: false,
        },
        (_, false) => Count::None,
    }
}

/// The `std.rt.Drop.drop` instance of a type that implements it: the impl
/// method and its type arguments (`Collected::drop_glue`).
pub type Hooks<'a> = dyn Fn(Ty) -> Option<(DefId, TyList)> + 'a;
