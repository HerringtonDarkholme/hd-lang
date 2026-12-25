//! The bytes that this crate and the stages written in hd give each other:
//! a symbol, and what the link's request reads of an emitted unit
//! ([`Emitted`], #2423). `selfhost/src/emit/unit.hd` writes and reads the
//! rest of a unit, which is bytes here. Types go by index into a list the
//! caller encodes with the program's type tables (`hd_types::wire`), as a
//! TIR body's do.
//!
//! Each type's codec is a listing of its variants and fields
//! ([`wire_enum!`], [`wire_struct!`]): the encoder's `match` and the
//! decoder's constructors are exhaustive, so a new variant or field that
//! the listing lacks is a compile error. A variant's tag is its number in
//! the listing; [`VERSION`] names the listing.
//! Cost: linear in what is written or read, one byte per tag.

use std::collections::{BTreeMap, BTreeSet};

use hd_base::Hash128;
use hd_base::wire::{Reader, Writer};
use hd_types::Ty;

use super::{Global, Import, Part, ShimRequest, Sym, TraitTable};
use crate::rt::Helper;

/// The writer of a unit: its bytes, and the types they name by index.
#[derive(Default)]
pub(crate) struct Out {
    pub(crate) w: Writer,
    pub(crate) tys: Vec<Ty>,
    ty_at: hd_base::HashMap<Ty, u32>,
    /// The unit names something the module numbers: it is not stored.
    pub(super) unstorable: bool,
    /// The bytes are for this link's linker ([`super::request`]), which has
    /// the module's numbers, so such a name has a form.
    linked: bool,
}

impl Out {
    /// A writer for this link's own linker.
    pub(super) fn linked() -> Self {
        Self {
            linked: true,
            ..Self::default()
        }
    }

    /// Type `t`'s index among the types named so far.
    pub(crate) fn ty(&mut self, t: Ty) -> u32 {
        let next = u32::try_from(self.tys.len()).unwrap_or(u32::MAX);
        let at = *self.ty_at.entry(t).or_insert(next);
        if at == next {
            self.tys.push(t);
        }
        at
    }
}

/// The reader of a unit: its bytes and its types, decoded by the caller.
pub(crate) struct In<'a> {
    pub(super) r: Reader<'a>,
    pub(super) tys: &'a [Ty],
    /// Whether the link's own linker wrote it, for the module whose numbers
    /// it holds.
    linked: bool,
}

impl<'a> In<'a> {
    /// The reader of what this link's own linker wrote, whose types are
    /// `tys`.
    pub(super) fn linked(bytes: &'a [u8], tys: &'a [Ty]) -> Self {
        In {
            r: Reader::new(bytes),
            tys,
            linked: true,
        }
    }
}

/// A value's stored form.
pub(crate) trait Wire: Sized {
    fn put(&self, o: &mut Out);
    /// `None` when the bytes do not hold one: the unit is a miss.
    fn get(i: &mut In<'_>) -> Option<Self>;
}

/// The codec of a struct with named fields.
macro_rules! wire_struct {
    ($t:ty { $($f:ident),* $(,)? }) => {
        impl Wire for $t {
            fn put(&self, o: &mut Out) {
                let Self { $($f),* } = self;
                $( $f.put(o); )*
            }
            fn get(i: &mut In<'_>) -> Option<Self> {
                Some(Self { $( $f: Wire::get(i)? ),* })
            }
        }
    };
}

/// The codec of an enum: each variant by its tag, then its fields.
macro_rules! wire_enum {
    ($t:ty { $( $tag:literal => $v:ident $( ( $($a:ident),+ ) )? $( { $($f:ident),+ } )? ),+ $(,)? }) => {
        impl Wire for $t {
            fn put(&self, o: &mut Out) {
                match self {
                    $( Self::$v $( ( $($a),+ ) )? $( { $($f),+ } )? => {
                        o.w.u8($tag);
                        $( $( $a.put(o); )+ )?
                        $( $( $f.put(o); )+ )?
                    } )+
                }
            }
            fn get(i: &mut In<'_>) -> Option<Self> {
                Some(match i.r.u8() {
                    $( $tag => Self::$v $( ( $( wire_field!(i, $a) ),+ ) )? $( { $( $f: Wire::get(i)? ),+ } )?, )+
                    _ => return None,
                })
            }
        }
    };
}

/// One tuple field's decoding, named by the listing for the encoder.
macro_rules! wire_field {
    ($i:ident, $a:ident) => {
        Wire::get($i)?
    };
}

impl Wire for u8 {
    fn put(&self, o: &mut Out) {
        o.w.u8(*self);
    }
    fn get(i: &mut In<'_>) -> Option<Self> {
        Some(i.r.u8())
    }
}
impl Wire for bool {
    fn put(&self, o: &mut Out) {
        o.w.u8(u8::from(*self));
    }
    fn get(i: &mut In<'_>) -> Option<Self> {
        match i.r.u8() {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }
}
impl Wire for u32 {
    fn put(&self, o: &mut Out) {
        o.w.u32(*self);
    }
    fn get(i: &mut In<'_>) -> Option<Self> {
        Some(i.r.u32())
    }
}
impl Wire for u16 {
    fn put(&self, o: &mut Out) {
        o.w.u32(u32::from(*self));
    }
    fn get(i: &mut In<'_>) -> Option<Self> {
        u16::try_from(i.r.u32()).ok()
    }
}
impl Wire for i32 {
    fn put(&self, o: &mut Out) {
        o.w.u32(self.cast_unsigned());
    }
    fn get(i: &mut In<'_>) -> Option<Self> {
        Some(i.r.u32().cast_signed())
    }
}
impl Wire for u64 {
    fn put(&self, o: &mut Out) {
        o.w.u64(*self);
    }
    fn get(i: &mut In<'_>) -> Option<Self> {
        Some(i.r.u64())
    }
}
impl Wire for i64 {
    fn put(&self, o: &mut Out) {
        o.w.u64(self.cast_unsigned());
    }
    fn get(i: &mut In<'_>) -> Option<Self> {
        Some(i.r.u64().cast_signed())
    }
}
impl Wire for usize {
    fn put(&self, o: &mut Out) {
        o.w.u64(*self as u64);
    }
    fn get(i: &mut In<'_>) -> Option<Self> {
        usize::try_from(i.r.u64()).ok()
    }
}
impl Wire for Hash128 {
    fn put(&self, o: &mut Out) {
        o.w.hash(*self);
    }
    fn get(i: &mut In<'_>) -> Option<Self> {
        Some(i.r.hash())
    }
}
impl Wire for String {
    fn put(&self, o: &mut Out) {
        o.w.str(self);
    }
    fn get(i: &mut In<'_>) -> Option<Self> {
        Some(i.r.str().to_owned())
    }
}
/// A compiler-written reason (`Reason::Conservative`): each distinct one
/// is kept once for the process, so their number is that of the literals
/// in the compiler, however many units are read.
impl Wire for &'static str {
    fn put(&self, o: &mut Out) {
        o.w.str(self);
    }
    fn get(i: &mut In<'_>) -> Option<Self> {
        static KEPT: std::sync::Mutex<BTreeSet<&'static str>> =
            std::sync::Mutex::new(BTreeSet::new());
        let s = i.r.str();
        let mut kept = KEPT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(k) = kept.get(s) {
            return Some(k);
        }
        let k: &'static str = Box::leak(s.to_owned().into_boxed_str());
        kept.insert(k);
        Some(k)
    }
}
impl Wire for Ty {
    fn put(&self, o: &mut Out) {
        let at = o.ty(*self);
        o.w.u32(at);
    }
    fn get(i: &mut In<'_>) -> Option<Self> {
        i.tys.get(i.r.u32() as usize).copied()
    }
}
impl<T: Wire> Wire for Box<T> {
    fn put(&self, o: &mut Out) {
        (**self).put(o);
    }
    fn get(i: &mut In<'_>) -> Option<Self> {
        T::get(i).map(Box::new)
    }
}
impl<T: Wire> Wire for Box<[T]> {
    fn put(&self, o: &mut Out) {
        o.w.len_of(self);
        for x in self {
            x.put(o);
        }
    }
    fn get(i: &mut In<'_>) -> Option<Self> {
        Vec::<T>::get(i).map(Vec::into_boxed_slice)
    }
}
impl<T: Wire> Wire for Option<T> {
    fn put(&self, o: &mut Out) {
        match self {
            None => o.w.u8(0),
            Some(x) => {
                o.w.u8(1);
                x.put(o);
            }
        }
    }
    fn get(i: &mut In<'_>) -> Option<Self> {
        match i.r.u8() {
            0 => Some(None),
            1 => T::get(i).map(Some),
            _ => None,
        }
    }
}
impl<T: Wire> Wire for Vec<T> {
    fn put(&self, o: &mut Out) {
        o.w.len_of(self);
        for x in self {
            x.put(o);
        }
    }
    fn get(i: &mut In<'_>) -> Option<Self> {
        let n = i.r.count();
        let mut v = Vec::with_capacity(n);
        for _ in 0..n {
            v.push(T::get(i)?);
        }
        i.r.ok().then_some(v)
    }
}
impl<T: Wire + Ord> Wire for BTreeSet<T> {
    fn put(&self, o: &mut Out) {
        // ruled out: the cache wire format's length word, not emitted code.
        // ast-grep-ignore: wasm-address-class
        o.w.u32(u32::try_from(self.len()).unwrap_or(u32::MAX));
        for x in self {
            x.put(o);
        }
    }
    fn get(i: &mut In<'_>) -> Option<Self> {
        Vec::<T>::get(i).map(|v| v.into_iter().collect())
    }
}
impl<K: Wire + Ord, V: Wire> Wire for BTreeMap<K, V> {
    fn put(&self, o: &mut Out) {
        // ruled out: the cache wire format's length word, not emitted code.
        // ast-grep-ignore: wasm-address-class
        o.w.u32(u32::try_from(self.len()).unwrap_or(u32::MAX));
        for (k, v) in self {
            k.put(o);
            v.put(o);
        }
    }
    fn get(i: &mut In<'_>) -> Option<Self> {
        Vec::<(K, V)>::get(i).map(|v| v.into_iter().collect())
    }
}
impl<T: Wire, const N: usize> Wire for [T; N] {
    fn put(&self, o: &mut Out) {
        for x in self {
            x.put(o);
        }
    }
    fn get(i: &mut In<'_>) -> Option<Self> {
        let mut v = Vec::with_capacity(N);
        for _ in 0..N {
            v.push(T::get(i)?);
        }
        v.try_into().ok()
    }
}
macro_rules! wire_tuple {
    ($($t:ident $x:ident),+) => {
        impl<$($t: Wire),+> Wire for ($($t,)+) {
            fn put(&self, o: &mut Out) {
                let ($($x,)+) = self;
                $( $x.put(o); )+
            }
            fn get(i: &mut In<'_>) -> Option<Self> {
                Some(($( wire_field!(i, $x), )+))
            }
        }
    };
}
wire_tuple!(A a, B b);
wire_tuple!(A a, B b, C c);
wire_tuple!(A a, B b, C c, D d);
wire_tuple!(A a, B b, C c, D d, E e);

wire_enum!(hd_layout::Val {
    0 => I32,
    1 => I64,
    2 => F32,
    3 => F64,
    4 => V128,
});

/// The codec of a one-field tuple struct.
macro_rules! wire_newtype {
    ($t:ty) => {
        impl Wire for $t {
            fn put(&self, o: &mut Out) {
                self.0.put(o);
            }
            fn get(i: &mut In<'_>) -> Option<Self> {
                Some(Self(Wire::get(i)?))
            }
        }
    };
}
wire_newtype!(super::DataId);
wire_struct!(super::DataAddr { data, offset });
wire_struct!(crate::rt::RootProvider {
    key,
    supers,
    vtable,
    wrap,
    owned
});

impl Wire for Box<str> {
    fn put(&self, o: &mut Out) {
        o.w.str(self);
    }
    fn get(i: &mut In<'_>) -> Option<Self> {
        Some(i.r.str().into())
    }
}

wire_enum!(Helper {
        0 => MemoryCopy { source, dest },
        1 => MemoryFill(a),
        2 => CanCancel,
        3 => CancellationRoot,
        4 => EntryInit { inits },
        5 => EntryPoll { main, providers, results, report, then, bang, context },
        6 => CheckedPoll { poll, audit },
        7 => CollectPoll { poll },
        8 => TestPoll { polls, reinit },
        9 => TestInit { inits },
        10 => TestPollPart { polls },
        11 => TestInitWalk { inits, graph },
        12 => TestInitPart { inits },
        13 => EntryReset,
        14 => Teardown,
        15 => Collect,
        16 => CycleTrace,
        17 => CycleRelease,
        18 => CycleFree,
        19 => Opaque,
        20 => Panic(a),
        21 => PanicStr,
        24 => PanicWith,
        25 => ToBuf,
        26 => Alloc,
        27 => New,
        28 => NewFixed { size },
        29 => AllocClass { class, bytes },
        30 => FreeClass,
        31 => FreeClassLoaded,
        32 => FreeFrame,
        33 => Str,
        34 => ReleaseRef,
        35 => ReleaseDrain,
        36 => RetainKnown,
        37 => ReleaseKnown,
        40 => RetainFields { leaves, parts },
        41 => ReleaseSpilled { size, leaves, shim },
        42 => DropParts { leaves, parts },
        43 => ListBuf { elem },
        44 => DropElems { elem },
        45 => CtxFind,
        46 => CtxNew,
        47 => RowAdapter(a),
        48 => CopyElems { elem },
        52 => MapSeed,
        62 => DynSlot { target, body, retained_result, leaves, table, params, results, receiver, own, given, ctx },
        63 => DynRead { target, retained_result, read, params, results, receiver, own, given, ctx },
        68 => TypeIdOf(a),
        69 => TypeInfo(a),
        70 => RuntimeType(a),
        71 => DynTrap { params, results },
        74 => StrAppend,
        75 => FmtInt { signed },
        76 => StrEq,
        77 => BytesIndexSet(a),
        78 => BytesIndex,
        79 => BytesIndexPair,
        80 => BytesMismatch,
        82 => HostPrim { name, result },
        83 => ForbidCheck,
        84 => HostCold { module, method, args, area, counts, res },
        85 => HostPoll { blocking, module, method, args, area, res },
        86 => HostCancel,
        87 => HostDrive { blocking, module, method, args, area, counts, res },
        88 => Drive { blocking, cold, params, results },
        89 => HostCall { module, method, args, result, owned },
        90 => HandleSlot { inner, params, ctx, results },
        91 => PackageHandleRelease { module },
        92 => Fit,
        93 => LebPut,
        94 => LebGet,
        95 => Enc(a),
        96 => Dec(a),
        97 => Frame(a),
        98 => FrameEnsure(a),
        99 => PollCheck,
        100 => CancelCheck,
        101 => CancelEnter,
        102 => CancelLeave,
        103 => CancelChild,
        104 => WakeMark,
        105 => WakeTake,
        106 => WakeSlot,
        107 => WakeRegister,
        108 => WakeRemove,
        109 => WakeSignal,
        110 => WakerNew,
        111 => WakerParent,
        112 => WakerSlot,
        113 => WakerLive,
        114 => WakerDrop,
        115 => WakeLink,
        116 => WakeNotify,
        117 => EntryCancel { abandon },
        118 => EntryCall { func },
        119 => RetainAny,
        120 => ChildDrop,
        121 => CleanupCold,
        122 => CleanupPoll,
        123 => CleanupCancel,
        124 => PendingCold { results },
        125 => PendingPoll { results },
        126 => PendingCancel,
        127 => WaitCell,
        128 => WaitCold,
        129 => WaitPoll,
        130 => WaitSignal,
        131 => IdleHook,
        132 => IdleWake,
        133 => ThreadStart,
        134 => IdleBlock,
        135 => Race { part, results, counted },
        136 => RaceDrop { results, counted },
        137 => All { part, elem },
        138 => PathIsWindows,
        139 => NewCycle,
        140 => NewFixedCycle { size },
        143 => StepForeign,
});

wire_enum!(super::Address {
    0 => Static(at),
    1 => Binding(key),
});
wire_enum!(Sym {
    0 => Inst(a),
    1 => Shim(a, b, c, d),
    2 => CellDrop(a),
    3 => Part(a, b),
    4 => Helper(a),
    5 => Import(a),
});
wire_enum!(Part {
    0 => Body,
    1 => Poll,
    2 => Cancel,
    3 => Drop,
    4 => Lent,
    5 => Indirect,
});
wire_struct!(Import {
    module,
    name,
    params,
    results
});
wire_struct!(super::DescriptorKey { kind });
wire_enum!(Global {
    0 => Forbid,
    1 => HeapTop,
    2 => HeapEnd,
    3 => HashSeed,
    4 => HashSeedReady,
    5 => MapSeedCounter,
    6 => Aband,
    7 => AbSeen,
    8 => Rewake,
    9 => IdleHook,
    11 => Root,
    12 => Owner,
    13 => WakeTab,
    14 => WakeCap,
    15 => BlockingWakes,
    16 => NodeTab,
    17 => NodeCap,
    18 => NodeLen,
    19 => NodeFree,
    23 => Waker,
    24 => WakeBit,
    25 => AllPolls,
    26 => ReleaseHead,
    27 => Releasing,
    28 => Tracing,
    29 => Stack,
    30 => StackLimit,
    31 => SessionData,
    32 => Binding(a),
    33 => Storage(a, b, c),
    34 => PathDialect,
    35 => HeldLocks,
    36 => StepRoots,
    37 => HeapFloor,
    38 => LoanResult,
});

use crate::boundary::{
    CallRes, LBuild, LCodec, LEnum, LFill, LHandle, LHeld, LNamed, LObject, LSeq, LTable, LTy,
    LWalk,
};
use crate::rt::{
    Counted, Elem, HostCounts, RefLayout, RefRead, ShimSyms, Skip, SlotCtx, TestGraph, TypeIdParts,
};
use crate::task::{HostArg, HostRes};
use crate::views::CountAction;
use hd_layout::shims::{Portion, Shim};
use hd_layout::{Disc, Discr, Enc, Flat, Leaf, Mem, Niche};
use hd_tir::own::Reason;

wire_struct!(TestGraph {
    at,
    unit_offsets,
    units,
    scratch
});
wire_struct!(TypeIdParts { name, shown });
wire_struct!(RefRead { value });
wire_struct!(SlotCtx { ids, forward });
wire_struct!(RefLayout {
    size,
    leaves,
    counted
});
wire_struct!(Elem {
    size,
    leaves,
    counted,
    parts,
    cyclic,
    leaf
});
wire_struct!(HostCounts { borrowed, owned });
wire_struct!(ShimSyms {
    retain,
    release,
    retain_value,
    release_value,
    width,
    hooked,
    release_at,
    retain_at,
    in_place,
    small,
    skip
});
wire_struct!(Skip {
    cell,
    leaf,
    lo,
    mask,
    then
});
wire_struct!(crate::rt::row::RowAdapter {
    params,
    results,
    entries,
    open,
    code
});
wire_struct!(crate::rt::row::RowEntry {
    required,
    supplier,
    projection
});
wire_struct!(Leaf {
    offset,
    val,
    bytes,
    signed
});
wire_struct!(Niche {
    offset,
    bytes,
    size,
    start,
    end
});
wire_struct!(Mem {
    size,
    align,
    leaves,
    niche,
    uninhabited
});
wire_struct!(Discr { leaf, value, enc });
wire_struct!(Flat {
    mem,
    disc,
    positions,
    offsets,
    leaves
});
wire_struct!(LEnum { layout, variants });
wire_struct!(LCodec {
    vals,
    size,
    leaves,
    codec
});
wire_struct!(LHeld { vals, size, leaves });
wire_struct!(LSeq {
    held,
    size,
    align,
    leaves,
    ty,
    span,
    build
});
wire_struct!(LBuild { calls, run, left });
wire_struct!(LTable {
    held,
    key,
    val,
    walk,
    build
});
wire_struct!(LWalk {
    cursor,
    calls,
    next,
    some,
    key_leaves,
    val_leaves,
    cursor_counted
});
wire_struct!(LFill { calls, left });
wire_struct!(LObject {
    ptr,
    elem,
    recursive,
    tracked,
    ty
});
/// A handle's vtable and a recursive type's codec are numbered by the
/// module: no unit names one, and the link's own linker has the numbers.
macro_rules! numbered {
    ($t:ident { $($f:ident),* }) => {
        impl Wire for $t {
            fn put(&self, o: &mut Out) {
                let Self { $($f),* } = self;
                o.unstorable |= !o.linked;
                $( $f.put(o); )*
            }
            fn get(i: &mut In<'_>) -> Option<Self> {
                if !i.linked {
                    return None;
                }
                $( let $f = Wire::get(i)?; )*
                Some(Self { $($f),* })
            }
        }
    };
}
numbered!(LHandle {
    ptr,
    vtable,
    wrap,
    release
});
numbered!(LNamed { id, vals });

wire_enum!(Counted {
    0 => None,
    1 => Address { index, known },
    3 => Optional { index, known },
    4 => Shims(a),
});
wire_enum!(HostArg {
    0 => Str,
    1 => Scalar(a),
    2 => Buf(a),
    4 => Span(a),
    5 => Usize,
});
wire_enum!(HostRes {
    0 => Void,
    1 => Tags,
    2 => Buf(a),
});
wire_enum!(CallRes {
    0 => Void,
    1 => Scalar(a),
    2 => Buf(a),
    3 => Handle(a),
    4 => Usize,
});
wire_enum!(LTy {
    0 => Void,
    1 => Int { bits, signed },
    2 => Char,
    3 => F32,
    4 => F64,
    5 => Str(a),
    9 => Record(a),
    10 => Enum(a),
    11 => Handle(a),
    12 => Codec(a),
    13 => Named(a),
    15 => Never(a),
    16 => Object(a),
    17 => Seq(a),
    18 => Table(a),
});
wire_enum!(CountAction {
    0 => Retain,
    1 => Release,
    2 => Free,
});
wire_enum!(Reason {
    0 => Stored,
    1 => SecondOwner,
    2 => LastUse,
    3 => Overwritten,
    4 => Cancelled,
    6 => PointerLoan,
    7 => ByDesign,
    8 => Conservative(a),
});
wire_enum!(Shim {
    0 => Retain,
    1 => Release,
    2 => CellDrop,
});
wire_enum!(Portion {
    0 => All,
    1 => Thin,
    2 => Rest,
});
wire_enum!(Enc {
    0 => Direct,
    1 => Niche { untagged, first, last, start, bytes },
});
wire_enum!(Disc {
    0 => One(a),
    1 => Cell(a),
});

wire_struct!(super::TraitTable {
    at,
    from,
    names,
    shims
});

/// The version of the stored form of a unit (`VERSION` of
/// `selfhost/src/emit/unit.hd`). A stored unit of another version is a miss.
const VERSION: u32 = 33;

/// Bytes, and the types they name by index.
pub(crate) type Stored = (Vec<u8>, Vec<Ty>);

/// One instance's or count shim's unit, as the emitter gives it and the linker
/// takes it (`selfhost/src/emit/unit.hd`). The link's request answers what the
/// unit asks for, which comes first in it, and copies the bytes.
pub(crate) struct Emitted {
    /// Its stored form.
    pub(crate) stored: Stored,
    /// How many values its function takes.
    pub(crate) width: u32,
    /// The count shims it asks for, each with its shape.
    pub(super) shims: Vec<(Hash128, ShimRequest)>,
    /// The vtables it asks for, in the order of its static objects.
    pub(super) tables: Vec<TraitTable>,
}

impl Emitted {
    /// The unit stored as `stored`; `None` for bytes of another version.
    ///
    /// Cost: linear in what it asks for, not in its code.
    pub(crate) fn read(stored: Stored) -> Option<Self> {
        let i = &mut In {
            r: Reader::new(&stored.0),
            tys: &stored.1,
            linked: false,
        };
        if i.r.u32() != VERSION {
            return None;
        }
        let width = Wire::get(i)?;
        let shims = Wire::get(i)?;
        let mut tables = Vec::new();
        for _ in 0..i.r.count() {
            match i.r.u8() {
                // The closure object of a function of its own.
                0 => drop(u32::get(i)?),
                1 => tables.push(Wire::get(i)?),
                _ => return None,
            }
        }
        i.r.ok().then_some(())?;
        Some(Emitted {
            stored,
            width,
            shims,
            tables,
        })
    }

    /// The count shims it asks for, in order.
    pub(crate) fn shims(&self) -> impl Iterator<Item = ShimRequest> {
        self.shims.iter().map(|&(_, ask)| ask)
    }
}

/// The stored form of a symbol for the emitter, and the types it names, or
/// `None` for one that holds a number of the module.
pub(crate) fn symbol(s: &Sym) -> Option<Stored> {
    let mut o = Out::default();
    s.put(&mut o);
    (!o.unstorable).then_some((o.w.bytes, o.tys))
}

#[cfg(feature = "testing")]
#[path = "../../tests/support/unit_wire.rs"]
pub(crate) mod tests;
