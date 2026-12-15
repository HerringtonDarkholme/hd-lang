//! The intrinsic table (`trait.impl.intrinsic.shape`): every key a std
//! declaration may name in `@intrinsic("key")`, with the signature shapes
//! the compiler implements for it. Lowering checks each std declaration
//! against its row once, when it lowers the declaration's header; every
//! later stage, the backends included, reads an intrinsic call's arguments
//! by position under that guarantee.
//!
//! A shape fixes the parameter count (the receiver first), each
//! parameter's kind, the number of the function's own type parameters
//! (lifetimes aside) and the result's kind. A kind is coarse where the
//! lowering reads a value whole (a type parameter, a container of any
//! element) and exact where it reads the value's representation (a scalar
//! width, a string's two words).
//!
//! The compiler also gives four seeded std functions an intrinsic body
//! that no declaration names (`seed.rs`): `panic_message`, `box`,
//! `task_all` and `test_case`. Seeding builds their signatures, so they
//! have no row here.

use hd_types::AdtId;
use hd_types::{Prim, Ty, TyData};

use crate::iface::{FnSig, Names};

/// The kind of one parameter or of the result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Any type: a type parameter, or a value the lowering moves whole.
    Any,
    /// Exactly this type: a primitive, `void` or `never`.
    Is(Ty),
    /// The named type (a struct, enum or newtype), with any arguments.
    Named(&'static str),
    /// A reference of this form: `&`, `&mut`, `*` or `*mut`.
    Ref { mutable: bool, counted: bool },
    /// `T?`, of any `T`.
    Opt,
    /// A tuple of this many elements.
    Tuple(u8),
    /// A fixed tuple whose element representations must match exactly.
    ExactTuple(&'static [Ty]),
    /// A function type.
    Fn,
}

/// One signature an intrinsic accepts.
#[derive(Clone, Copy, Debug)]
pub struct Shape {
    /// The function's own type parameters, lifetimes aside.
    pub generics: u8,
    /// The parameters in order, the receiver first.
    pub params: &'static [Kind],
    pub ret: Kind,
    /// The parameters, by bit, that hold a raw address the intrinsic reads
    /// or writes memory through, or makes a reference from (`load_u32`,
    /// both of `copy`'s, `Ptr.read`, `Ptr.as_ref`): an access through one
    /// is an access of whatever owns that memory ([`raw_addresses`]).
    pub addresses: u8,
    /// The parameter whose storage the result is a view of, sharing it
    /// without a copy (`bytes_slice`'s text): the result lives no longer
    /// than that argument's owner keeps it ([`view_argument`]). An empty
    /// view is the empty value and holds no block of the argument's.
    pub view: Option<u8>,
    /// Whether the lowering is a host operation that crosses the host
    /// boundary (`module.boundary.direction`): each parameter leaves hd
    /// through its boundary codec, and the result, a `Suspend[T]`'s `T`,
    /// enters hd through its own ([`crosses_host`]).
    pub host: bool,
    /// Whether the compiler supplies the intrinsic's code as an ordinary
    /// body at each instance, which takes its arguments by its declared
    /// parameters as any function does ([`supplies_body`]), rather than
    /// a lowering in place.
    pub body: bool,
}

use Kind::{Any, ExactTuple, Fn, Is, Named, Opt, Tuple};

const STR: Kind = Is(Ty::STRING);
const BOOL: Kind = Is(Ty::BOOL);
const VOID: Kind = Is(Ty::VOID);
const NEVER: Kind = Is(Ty::NEVER);
const CHAR: Kind = Is(Ty::prim(Prim::Char));
const U8: Kind = Is(Ty::prim(Prim::U8));
const U16: Kind = Is(Ty::prim(Prim::U16));
const U32: Kind = Is(Ty::prim(Prim::U32));
const U64: Kind = Is(Ty::prim(Prim::U64));
const U64_PAIR: Kind = ExactTuple(&[Ty::prim(Prim::U64), Ty::prim(Prim::U64)]);
const I32: Kind = Is(Ty::prim(Prim::I32));
const I64: Kind = Is(Ty::prim(Prim::I64));
const USIZE: Kind = Is(Ty::prim(Prim::Usize));
const F32: Kind = Is(Ty::prim(Prim::F32));
const F64: Kind = Is(Ty::prim(Prim::F64));
const LIST: Kind = Named("List");
const SUSPEND: Kind = Named("Suspend");
const PTR: Kind = Named("Ptr");
/// A `std.simd` vector or mask; each `simd_` key is one `VecOp`
/// (`hd_tir::ir::VecOp::from_key`).
const SIMD: Kind = Named("Simd");
const MASK: Kind = Named("Mask");
const REF: Kind = Kind::Ref {
    mutable: false,
    counted: false,
};
const REF_MUT: Kind = Kind::Ref {
    mutable: true,
    counted: false,
};
const COUNTED_MUT: Kind = Kind::Ref {
    mutable: true,
    counted: true,
};

const fn s(generics: u8, params: &'static [Kind], ret: Kind) -> Shape {
    Shape {
        generics,
        params,
        ret,
        addresses: 0,
        view: None,
        host: false,
        body: false,
    }
}

/// [`s`] for an intrinsic whose code the compiler supplies as an ordinary
/// body ([`Shape::body`]).
const fn body(generics: u8, params: &'static [Kind], ret: Kind) -> Shape {
    Shape {
        body: true,
        ..s(generics, params, ret)
    }
}

/// [`s`] for an intrinsic lowered as a host operation whose arguments and
/// result cross the host boundary ([`Shape::host`]).
const fn host(generics: u8, params: &'static [Kind], ret: Kind) -> Shape {
    Shape {
        host: true,
        ..s(generics, params, ret)
    }
}

/// [`s`] for an intrinsic that accesses memory through the parameters
/// `addresses` marks by bit ([`Shape::addresses`]).
const fn raw(addresses: u8, generics: u8, params: &'static [Kind], ret: Kind) -> Shape {
    Shape {
        addresses,
        ..s(generics, params, ret)
    }
}

/// [`s`] for an intrinsic whose result is a view of parameter `arg`'s
/// storage ([`Shape::view`]).
const fn view(arg: u8, generics: u8, params: &'static [Kind], ret: Kind) -> Shape {
    Shape {
        view: Some(arg),
        ..s(generics, params, ret)
    }
}

/// Every intrinsic key with its shapes, sorted by key for a binary search.
/// A static table: nothing builds it at run time.
pub static INTRINSICS: &[(&str, &[Shape])] = &[
    ("block_on", &[s(1, &[SUSPEND], Named("BlockOn"))]),
    ("build_id", &[body(0, &[], U64)]),
    ("bytes_at", &[s(0, &[STR, USIZE], U8)]),
    ("bytes_index", &[s(0, &[STR, USIZE, U8], USIZE)]),
    (
        "bytes_index_pair",
        &[s(0, &[STR, USIZE, U8, U8, USIZE], USIZE)],
    ),
    (
        "bytes_index_set",
        &[s(0, &[STR, USIZE, U64, U64, U64, U64], USIZE)],
    ),
    ("bytes_len", &[s(0, &[STR], USIZE)]),
    ("bytes_mismatch", &[s(0, &[STR, STR], USIZE)]),
    ("bytes_slice", &[view(0, 0, &[STR, USIZE, USIZE], STR)]),
    ("caller_args", &[s(0, &[], LIST)]),
    ("caller_location", &[s(0, &[], Named("Location"))]),
    ("char_from_scalar", &[s(0, &[U32], Opt)]),
    ("char_scalar", &[s(0, &[CHAR], U32)]),
    ("count_release", &[s(1, &[Any], VOID)]),
    ("count_retain", &[s(1, &[Any], VOID)]),
    ("crossing_run", &[body(0, &[U32, LIST], Opt)]),
    ("crossing_sent", &[body(1, &[Any], LIST)]),
    ("crossing_unique", &[body(1, &[REF_MUT], VOID)]),
    ("dbg_printer", &[body(1, &[], Fn)]),
    ("dbg_write", &[s(0, &[STR], VOID)]),
    ("debug_texts", &[body(1, &[Any, LIST], LIST)]),
    ("descriptor_glue_mask", &[s(0, &[], USIZE)]),
    ("downcast_mut", &[s(1, &[REF_MUT], Opt)]),
    ("downcast_ref", &[s(1, &[REF], Opt)]),
    ("entry_write", &[s(0, &[STR], VOID)]),
    ("f32_from_bits", &[s(0, &[U32], F32)]),
    ("f32_to_bits", &[s(0, &[F32], U32)]),
    ("f64_from_bits", &[s(0, &[U64], F64)]),
    ("f64_to_bits", &[s(0, &[F64], U64)]),
    ("facts_of", &[s(1, &[Any], Named("Facts"))]),
    ("fn_call", &[s(0, &[REF, Any], Any)]),
    ("fn_mut_call", &[s(0, &[REF_MUT, Any], Any)]),
    (
        "format_int",
        &[
            s(0, &[I64, PTR], Tuple(2)),
            s(0, &[U64, PTR], Tuple(2)),
            s(1, &[Any, PTR], Tuple(2)),
        ],
    ),
    ("held_locks_add", &[s(0, &[I32], VOID)]),
    ("int_count_ones", &[s(0, &[Any], U32)]),
    ("int_leading_zeros", &[s(0, &[Any], U32)]),
    ("int_max", &[s(1, &[], Any)]),
    ("int_min", &[s(1, &[], Any)]),
    ("int_rotate_left", &[s(0, &[Any, U32], Any)]),
    ("int_rotate_right", &[s(0, &[Any, U32], Any)]),
    ("int_trailing_zeros", &[s(0, &[Any], U32)]),
    ("int_widening_mul", &[s(0, &[U64, U64], U64_PAIR)]),
    ("int_wrapping_add", &[s(0, &[Any, Any], Any)]),
    ("int_wrapping_mul", &[s(0, &[Any, Any], Any)]),
    ("int_wrapping_sub", &[s(0, &[Any, Any], Any)]),
    ("interface_of", &[body(1, &[], U64)]),
    ("is_copy", &[body(1, &[], BOOL)]),
    ("map_hash_seed", &[s(0, &[], U64)]),
    ("mem_atomic_add_u32", &[raw(0b1, 0, &[USIZE, U32], U32)]),
    ("mem_atomic_add_u64", &[raw(0b1, 0, &[USIZE, U64], U64)]),
    ("mem_atomic_and_u32", &[raw(0b1, 0, &[USIZE, U32], U32)]),
    ("mem_atomic_and_u64", &[raw(0b1, 0, &[USIZE, U64], U64)]),
    (
        "mem_atomic_cmpxchg_u32",
        &[raw(0b1, 0, &[USIZE, U32, U32], U32)],
    ),
    (
        "mem_atomic_cmpxchg_u64",
        &[raw(0b1, 0, &[USIZE, U64, U64], U64)],
    ),
    ("mem_atomic_fence", &[s(0, &[], VOID)]),
    ("mem_atomic_load_u32", &[raw(0b1, 0, &[USIZE], U32)]),
    ("mem_atomic_load_u64", &[raw(0b1, 0, &[USIZE], U64)]),
    ("mem_atomic_notify", &[raw(0b1, 0, &[USIZE, U32], U32)]),
    ("mem_atomic_or_u32", &[raw(0b1, 0, &[USIZE, U32], U32)]),
    ("mem_atomic_or_u64", &[raw(0b1, 0, &[USIZE, U64], U64)]),
    ("mem_atomic_store_u32", &[raw(0b1, 0, &[USIZE, U32], VOID)]),
    ("mem_atomic_store_u64", &[raw(0b1, 0, &[USIZE, U64], VOID)]),
    ("mem_atomic_sub_u32", &[raw(0b1, 0, &[USIZE, U32], U32)]),
    ("mem_atomic_sub_u64", &[raw(0b1, 0, &[USIZE, U64], U64)]),
    ("mem_atomic_swap_u32", &[raw(0b1, 0, &[USIZE, U32], U32)]),
    ("mem_atomic_swap_u64", &[raw(0b1, 0, &[USIZE, U64], U64)]),
    (
        "mem_atomic_wait_u32",
        &[raw(0b1, 0, &[USIZE, U32, I64], U32)],
    ),
    ("mem_atomic_xor_u32", &[raw(0b1, 0, &[USIZE, U32], U32)]),
    ("mem_atomic_xor_u64", &[raw(0b1, 0, &[USIZE, U64], U64)]),
    ("mem_copy", &[raw(0b11, 0, &[USIZE, USIZE, USIZE], VOID)]),
    ("mem_fill", &[raw(0b1, 0, &[USIZE, U8, USIZE], VOID)]),
    ("mem_grow", &[s(0, &[USIZE], Opt)]),
    ("mem_load_u16", &[raw(0b1, 0, &[USIZE], U16)]),
    ("mem_load_u32", &[raw(0b1, 0, &[USIZE], U32)]),
    ("mem_load_u64", &[raw(0b1, 0, &[USIZE], U64)]),
    ("mem_load_u8", &[raw(0b1, 0, &[USIZE], U8)]),
    ("mem_new_string", &[s(0, &[USIZE], STR)]),
    ("mem_pages", &[s(0, &[], USIZE)]),
    ("mem_ref_address", &[s(1, &[REF], USIZE)]),
    ("mem_store_u16", &[raw(0b1, 0, &[USIZE, U16], VOID)]),
    ("mem_store_u32", &[raw(0b1, 0, &[USIZE, U32], VOID)]),
    ("mem_store_u64", &[raw(0b1, 0, &[USIZE, U64], VOID)]),
    ("mem_store_u8", &[raw(0b1, 0, &[USIZE, U8], VOID)]),
    ("mem_string_bytes", &[s(0, &[STR], PTR)]),
    (
        "panic",
        &[s(0, &[STR, STR], VOID), s(0, &[STR, STR], NEVER)],
    ),
    ("path_is_windows", &[s(0, &[], BOOL)]),
    ("ptr_align_of", &[s(1, &[], USIZE)]),
    ("ptr_mut", &[raw(0b1, 0, &[PTR], REF_MUT)]),
    ("ptr_needs_drop", &[s(1, &[], BOOL)]),
    ("ptr_offset", &[s(0, &[PTR, USIZE], PTR)]),
    ("ptr_read", &[raw(0b1, 0, &[PTR], Any)]),
    ("ptr_ref", &[raw(0b1, 0, &[PTR], REF)]),
    ("ptr_size_of", &[s(1, &[], USIZE)]),
    ("ptr_write", &[raw(0b1, 0, &[PTR, Any], VOID)]),
    ("ref_identity", &[s(1, &[REF], Named("RefIdentity"))]),
    ("repl_write", &[s(0, &[STR], VOID)]),
    ("serve", &[body(1, &[REF_MUT, Named("Served")], LIST)]),
    ("simd_all", &[s(0, &[MASK], BOOL)]),
    ("simd_any", &[s(0, &[MASK], BOOL)]),
    ("simd_bitcast", &[s(2, &[SIMD], SIMD)]),
    ("simd_cast", &[s(1, &[SIMD], SIMD)]),
    ("simd_cast_mask", &[s(1, &[MASK], MASK)]),
    ("simd_count", &[s(0, &[MASK], USIZE)]),
    ("simd_dot_pairs", &[s(0, &[SIMD, SIMD], SIMD)]),
    ("simd_eq", &[s(0, &[SIMD, SIMD], MASK)]),
    ("simd_first_n", &[s(0, &[USIZE], MASK)]),
    ("simd_first_set", &[s(0, &[MASK], Opt)]),
    ("simd_ge", &[s(0, &[SIMD, SIMD], MASK)]),
    ("simd_gt", &[s(0, &[SIMD, SIMD], MASK)]),
    ("simd_interleave", &[s(0, &[SIMD, SIMD], Tuple(2))]),
    ("simd_lane", &[s(0, &[SIMD, USIZE], Any)]),
    ("simd_le", &[s(0, &[SIMD, SIMD], MASK)]),
    ("simd_load", &[s(0, &[REF, USIZE], SIMD)]),
    ("simd_load_str", &[s(0, &[STR, USIZE], SIMD)]),
    ("simd_lookup16", &[s(1, &[SIMD, SIMD], SIMD)]),
    ("simd_lt", &[s(0, &[SIMD, SIMD], MASK)]),
    ("simd_mask_splat", &[s(0, &[BOOL], MASK)]),
    ("simd_max", &[s(0, &[SIMD, SIMD], SIMD)]),
    ("simd_min", &[s(0, &[SIMD, SIMD], SIMD)]),
    ("simd_ne", &[s(0, &[SIMD, SIMD], MASK)]),
    ("simd_reduce_max", &[s(0, &[SIMD], Any)]),
    ("simd_reduce_min", &[s(0, &[SIMD], Any)]),
    ("simd_reduce_sum", &[s(0, &[SIMD], Any)]),
    ("simd_reverse", &[s(0, &[SIMD], SIMD)]),
    ("simd_saturating_add", &[s(0, &[SIMD, SIMD], SIMD)]),
    ("simd_saturating_sub", &[s(0, &[SIMD, SIMD], SIMD)]),
    ("simd_select", &[s(0, &[MASK, SIMD, SIMD], SIMD)]),
    ("simd_set_lanes", &[s(0, &[MASK], Named("MaskLanes"))]),
    ("simd_splat", &[s(0, &[Any], SIMD)]),
    ("simd_store", &[s(0, &[SIMD, REF_MUT, USIZE], VOID)]),
    ("simd_sum_pairs", &[s(0, &[SIMD], SIMD)]),
    ("simd_swizzle_dyn", &[s(0, &[SIMD, SIMD], SIMD)]),
    ("simd_test", &[s(0, &[MASK, USIZE], BOOL)]),
    ("simd_to_bitmask", &[s(0, &[MASK], U64)]),
    ("simd_widen", &[s(0, &[SIMD], Tuple(2))]),
    (
        "simd_with_lane",
        &[
            s(0, &[SIMD, USIZE, Any], SIMD),
            s(0, &[MASK, USIZE, BOOL], MASK),
        ],
    ),
    ("snapshot_update", &[s(0, &[STR], BOOL)]),
    ("step_foreign", &[s(1, &[], STR)]),
    ("step_mode", &[s(0, &[], U8)]),
    ("step_pick", &[body(1, &[U32, LIST], Opt)]),
    ("step_sent", &[body(2, &[Any], LIST)]),
    (
        "string_from_bytes",
        &[
            s(0, &[Named("Buffer"), USIZE], STR),
            s(0, &[STR, USIZE, USIZE], STR),
        ],
    ),
    ("string_lower", &[s(0, &[STR], STR)]),
    ("string_upper", &[s(0, &[STR], STR)]),
    ("stub_as", &[body(1, &[COUNTED_MUT], COUNTED_MUT)]),
    ("task_abandon", &[s(1, &[SUSPEND], VOID)]),
    ("task_all_frame", &[s(1, &[REF_MUT, PTR, USIZE], SUSPEND)]),
    ("task_cleanup_frame", &[s(1, &[SUSPEND], SUSPEND)]),
    ("task_idle_hook", &[s(0, &[Fn], VOID)]),
    ("task_pending_frame", &[s(1, &[], SUSPEND)]),
    ("task_race_frame", &[s(1, &[REF_MUT, PTR, USIZE], SUSPEND)]),
    ("task_step_frame", &[host(0, &[LIST], SUSPEND)]),
    ("task_thread_frame", &[s(0, &[USIZE, U32], SUSPEND)]),
    ("task_wait_cell", &[s(0, &[], COUNTED_MUT)]),
    ("task_wait_frame", &[s(0, &[COUNTED_MUT], SUSPEND)]),
    ("task_wait_signal", &[s(0, &[COUNTED_MUT], VOID)]),
    ("thread_spawn", &[s(1, &[USIZE, Fn, Fn], BOOL)]),
    ("threads_reachable", &[s(0, &[], BOOL)]),
    ("type_id_of", &[s(1, &[], Named("TypeId"))]),
    ("type_number", &[body(1, &[], U64)]),
    ("wire_put", &[body(1, &[], Fn)]),
    ("wire_take", &[body(1, &[], Fn)]),
];

/// The shapes of `key`, or `None` when no intrinsic has that key.
#[must_use]
pub fn shapes(key: &str) -> Option<&'static [Shape]> {
    INTRINSICS
        .binary_search_by(|(k, _)| (*k).cmp(key))
        .ok()
        .map(|i| INTRINSICS[i].1)
}

/// The parameters of intrinsic `key`, by bit, that hold an address it
/// accesses memory through ([`Shape::addresses`]), over all its shapes; 0
/// for any other key.
#[must_use]
pub fn raw_addresses(key: &str) -> u8 {
    shapes(key).map_or(0, |shapes| {
        shapes.iter().fold(0, |m, shape| m | shape.addresses)
    })
}

/// Whether intrinsic `key` makes a local reference from a raw address:
/// every shape's result is an uncounted reference ([`Kind::Ref`]) and one
/// parameter holds the address it is made from ([`Shape::addresses`]),
/// as `Ptr.as_ref` and `Ptr.as_mut` declare. `false` for any other key.
#[must_use]
pub fn address_reference(key: &str) -> bool {
    shapes(key).is_some_and(|shapes| {
        !shapes.is_empty()
            && shapes.iter().all(|shape| {
                matches!(shape.ret, Kind::Ref { counted: false, .. })
                    && shape.addresses.is_power_of_two()
            })
    })
}

/// The parameter whose storage every shape of intrinsic `key` returns a
/// view of ([`Shape::view`]); `None` when any shape copies, or for any
/// other key.
#[must_use]
pub fn view_argument(key: &str) -> Option<u8> {
    let shapes = shapes(key)?;
    let first = shapes.first()?.view?;
    shapes
        .iter()
        .all(|shape| shape.view == Some(first))
        .then_some(first)
}

/// Whether intrinsic `key` is a host operation whose arguments and result
/// cross the host boundary through their codecs ([`Shape::host`]): every
/// shape of it is; `false` for any other key.
#[must_use]
pub fn crosses_host(key: &str) -> bool {
    shapes(key).is_some_and(|shapes| shapes.iter().all(|shape| shape.host))
}

/// Whether the compiler supplies intrinsic `key`'s code as an ordinary
/// body ([`Shape::body`]): every shape of it does; `false` for any other
/// key. A call of one passes its arguments as a call of any function
/// does, by the declared parameters.
#[must_use]
pub fn supplies_body(key: &str) -> bool {
    shapes(key).is_some_and(|shapes| shapes.iter().all(|shape| shape.body))
}

/// Whether `t` has kind `k`.
fn has_kind(names: &Names<'_>, t: Ty, k: Kind) -> bool {
    let is_named = |def: hd_base::DefId, name: &str| {
        names.paths.segment(hd_base::PathId::from_raw(def.raw())) == name
    };
    match (k, names.pool.get(t)) {
        (Any, _) => true,
        (Is(want), _) => t == want,
        (Named(name), TyData::Adt(AdtId::Declared(def), _)) => is_named(def, name),
        (
            Kind::Ref { mutable, counted },
            TyData::Ref {
                mutable: m,
                counted: c,
                ..
            },
        ) => mutable == m && counted == c,
        (Opt, TyData::Adt(AdtId::Declared(def), _)) => def == names.known.option,
        (Tuple(n), TyData::Adt(AdtId::Product { rest: false }, elems)) => {
            names.pool.list_items(elems).len() == usize::from(n)
        }
        (ExactTuple(want), TyData::Adt(AdtId::Product { rest: false }, elems)) => {
            // cost: one slice comparison, bounded by the fixed table width.
            names.pool.list_items(elems) == want
        }
        (Fn, TyData::Fn { .. }) => true,
        _ => false,
    }
}

/// Whether `sig` has `shape`.
fn fits(names: &Names<'_>, sig: &FnSig, shape: &Shape) -> bool {
    let own = sig.generics.iter().filter(|g| !g.lifetime).count();
    own == usize::from(shape.generics)
        && sig.params.len() == shape.params.len()
        && sig
            .params
            .iter()
            .zip(shape.params)
            .all(|((_, t), k)| has_kind(names, *t, *k))
        && has_kind(names, sig.ret, shape.ret)
}

/// Why a declaration does not fit the table.
#[derive(Debug, PartialEq, Eq)]
pub enum Misfit {
    /// No intrinsic has the key.
    Unknown,
    /// The signature has none of the key's shapes: their text.
    Shape(String),
}

/// Checks a declaration `@intrinsic(key)` with signature `sig` against
/// the table (`trait.impl.intrinsic.shape`).
pub fn check(names: &Names<'_>, key: &str, sig: &FnSig) -> Result<(), Misfit> {
    let shapes = shapes(key).ok_or(Misfit::Unknown)?;
    if shapes.iter().any(|shape| fits(names, sig, shape)) {
        return Ok(());
    }
    let text: Vec<String> = shapes.iter().map(|sh| show(names, sh)).collect();
    Err(Misfit::Shape(text.join("` or `")))
}

/// A shape as text, as in `fn[1](List) -> Suspend`.
fn show(names: &Names<'_>, shape: &Shape) -> String {
    let kind = |k: &Kind| match *k {
        Any => "_".to_owned(),
        Is(t) => crate::iface::show_ty(names, t),
        Named(n) => n.to_owned(),
        Kind::Ref { mutable, counted } => {
            let sigil = if counted { "*" } else { "&" };
            format!("{sigil}{}_", if mutable { "mut " } else { "" })
        }
        Opt => "_?".to_owned(),
        Tuple(n) => format!("({})", vec!["_"; usize::from(n)].join(", ")),
        ExactTuple(elems) => format!(
            "({})",
            elems
                .iter()
                .map(|t| crate::iface::show_ty(names, *t))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Fn => "fn(..)".to_owned(),
    };
    let params: Vec<String> = shape.params.iter().map(kind).collect();
    let generics = if shape.generics == 0 {
        String::new()
    } else {
        format!("[{}]", shape.generics)
    };
    format!(
        "fn{generics}({}) -> {}",
        params.join(", "),
        kind(&shape.ret)
    )
}

#[cfg(test)]
mod tests {
    use super::{INTRINSICS, view_argument};

    #[test]
    fn a_view_is_a_declared_fact_of_its_row() {
        assert_eq!(view_argument("bytes_slice"), Some(0));
        assert_eq!(view_argument("string_from_bytes"), None);
        assert_eq!(view_argument("no_such_key"), None);
    }

    #[test]
    fn the_table_is_sorted_with_one_row_per_key() {
        assert!(INTRINSICS.windows(2).all(|w| w[0].0 < w[1].0));
        assert!(INTRINSICS.iter().all(|(_, shapes)| !shapes.is_empty()));
    }
}
