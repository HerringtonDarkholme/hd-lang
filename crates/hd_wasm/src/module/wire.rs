//! The stored form of an emitted unit (#2423): what one instance's
//! emission made ([`super::Emitted`]), as bytes a later link merges
//! instead of emitting the instance again, as wasm-ld merges an object
//! file. A unit names only its own tables ([`Symbols::unit`]), so the
//! bytes hold no id of a module or a run. Types go by index into a list
//! the caller encodes with the program's type tables
//! (`hd_types::wire`), as a TIR body's do.
//!
//! Each type's codec is a listing of its variants and fields
//! ([`wire_enum!`], [`wire_struct!`]; `Op`'s is the instruction listing
//! of `op.rs`): the encoder's `match` and the decoder's constructors are
//! exhaustive, so a new variant or field that the listing lacks is a
//! compile error. A variant's tag is its number in the listing; the
//! entry's version names the listing.
//! Cost: linear in the unit's code and tables, one byte per tag.

use std::collections::{BTreeMap, BTreeSet};

use hd_base::Hash128;
use hd_base::wire::{Reader, Writer};
use hd_types::Ty;
use wasm_encoder::{BlockType, Ieee32, Ieee64, MemArg, ValType};

use super::{
    Edge, Edit, Emitted, Func, Global, GlobalId, Import, Ins, Part, SigId, Static, Stored, Sym,
    SymId, Symbols, Unit,
};
use crate::op::LabelListId;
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

    /// The bytes put so far: link hashes a function's as its fold key
    /// (`super::fold`).
    pub(crate) fn bytes(&self) -> &[u8] {
        &self.w.bytes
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
}

impl<'a> In<'a> {
    /// The reader of `bytes`, which name no type.
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        In {
            r: Reader::new(bytes),
            tys: &[],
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
    ($t:ty { $( $tag:literal => $v:ident $( ( $($a:ident),+ ) )? $( { $($f:ident),+ } )? ),+ $(,)? }
        $( unstored { $($u:ident),+ } )?) => {
        impl Wire for $t {
            fn put(&self, o: &mut Out) {
                match self {
                    $( Self::$v $( ( $($a),+ ) )? $( { $($f),+ } )? => {
                        o.w.u8($tag);
                        $( $( $a.put(o); )+ )?
                        $( $( $f.put(o); )+ )?
                    } )+
                    // A form no stored entry holds: unstorable, under the
                    // tag no reader takes, so an entry with one is a miss.
                    $( $( Self::$u )|+ => {
                        o.unstorable = true;
                        o.w.u8(u8::MAX);
                    } )?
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

// wasm-encoder's immediates that emission writes.
impl Wire for ValType {
    fn put(&self, o: &mut Out) {
        o.w.u8(match self {
            ValType::I32 => 0,
            ValType::I64 => 1,
            ValType::F32 => 2,
            ValType::F64 => 3,
            ValType::V128 => 4,
            // The listing has the scalars `hd_layout::Val` has: a unit
            // that names another type is emitted again each link.
            ValType::Ref(_) => {
                o.unstorable = true;
                5
            }
        });
    }
    fn get(i: &mut In<'_>) -> Option<Self> {
        Some(match i.r.u8() {
            0 => ValType::I32,
            1 => ValType::I64,
            2 => ValType::F32,
            3 => ValType::F64,
            4 => ValType::V128,
            _ => return None,
        })
    }
}
wire_enum!(BlockType {
    0 => Empty,
    1 => Result(a),
    2 => FunctionType(a),
});
wire_struct!(MemArg {
    offset,
    align,
    memory_index
});
impl Wire for Ieee32 {
    fn put(&self, o: &mut Out) {
        o.w.u32(self.bits());
    }
    fn get(i: &mut In<'_>) -> Option<Self> {
        Some(Ieee32::new(i.r.u32()))
    }
}
impl Wire for Ieee64 {
    fn put(&self, o: &mut Out) {
        o.w.u64(self.bits());
    }
    fn get(i: &mut In<'_>) -> Option<Self> {
        Some(Ieee64::new(i.r.u64()))
    }
}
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
wire_newtype!(LabelListId);
wire_newtype!(SymId);
wire_newtype!(GlobalId);
wire_newtype!(SigId);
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
wire_struct!(super::Count {
    to,
    width,
    retain,
    of
});
wire_enum!(super::Of {
    0 => Address,
    1 => Known,
    2 => Fresh,
    3 => Value,
});
wire_struct!(super::Site { at, tail });
wire_struct!(super::object::Pos { at, relocs });
wire_struct!(super::object::Reloc { at, kind });
wire_enum!(super::object::Kind {
    0 => Call { to, count, site },
    1 => GlobalGet(a),
    2 => GlobalSet(a),
    3 => Glue { to, plus },
    4 => TableSlot { to, plus },
    5 => Descriptor { to, key, plus },
    6 => Static(a),
    7 => Static64(a),
    8 => Indirect { sig, site },
    9 => VTable(a),
});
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
wire_enum!(super::Address {
    0 => Static(a),
    1 => Binding(a),
});
wire_enum!(Ins {
    0 => Op(a),
    1 => Static(a),
    2 => Call(a, b),
    3 => GlobalGet(a),
    4 => GlobalSet(a),
    5 => TableSlot(a),
    6 => Glue(a),
    7 => DrainGlue(a),
    8 => Descriptor(a, b),
    9 => CallIndirect(a, b),
    10 => VTable(a),
    13 => Static64(a),
    14 => Count(a, b),
}
// Emission expands them before `Module::define`, which the verifier
// checks (`crate::verify`): no stored function or unit holds one.
unstored { LoadAll, SpillBase });

use crate::boundary::{
    CallRes, LBuild, LCodec, LEnum, LFill, LHandle, LHeld, LNamed, LObject, LSeq, LTable, LTy,
    LWalk,
};
use crate::rt::{
    Counted, Elem, HostCounts, RefLayout, RefRead, ShimSyms, Skip, SlotCtx, TestGraph, TypeIdParts,
};
use crate::task::{FrameSpill, HostArg, HostRes};
use crate::views::{CountAction, CountOrigin};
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
wire_struct!(FrameSpill {
    start,
    size,
    row,
    reason,
    origin,
    names_counts
});
wire_struct!(Leaf {
    offset,
    val,
    bytes,
    signed
});
wire_struct!(CountOrigin {
    origin,
    site,
    action,
    subject,
    reason,
    inlined
});
wire_struct!(Stored {
    vals,
    counted,
    slot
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
/// module ([`super::Module::in_order`]): a unit that names one is emitted
/// again each link, never stored. The link's own linker has the numbers.
macro_rules! numbered {
    ($t:ident { $($f:ident),* }) => {
        impl Wire for $t {
            fn put(&self, o: &mut Out) {
                let Self { $($f),* } = self;
                o.unstorable |= !o.linked;
                $( $f.put(o); )*
            }
            fn get(_: &mut In<'_>) -> Option<Self> {
                None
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
wire_enum!(Static {
    0 => Bytes(a, b),
    1 => Record(a, b, c),
    2 => Slot(a, b),
    3 => Literal(a, b),
    4 => Room(a, b),
});
/// A package host interface goes in the module's contract once, by
/// content: a unit that records one is emitted again each link.
impl Wire for Edit {
    fn put(&self, o: &mut Out) {
        match self {
            Edit::Stored(a, b) => {
                o.w.u8(0);
                a.put(o);
                b.put(o);
            }
            Edit::StorageName(a, b, c) => {
                o.w.u8(1);
                a.put(o);
                b.put(o);
                c.put(o);
            }
            Edit::Frame(a, b) => {
                o.w.u8(2);
                a.put(o);
                b.put(o);
            }
            Edit::FrameSpill(a, b) => {
                o.w.u8(3);
                a.put(o);
                b.put(o);
            }
            Edit::PackageInterface(_) | Edit::CTable(_) => o.unstorable = true,
        }
    }
    fn get(i: &mut In<'_>) -> Option<Self> {
        Some(match i.r.u8() {
            0 => Edit::Stored(Wire::get(i)?, Wire::get(i)?),
            1 => Edit::StorageName(Wire::get(i)?, Wire::get(i)?, Wire::get(i)?),
            2 => Edit::Frame(Wire::get(i)?, Wire::get(i)?),
            3 => Edit::FrameSpill(Wire::get(i)?, Wire::get(i)?),
            _ => return None,
        })
    }
}

// A function's finish summaries (`super::memo`).
impl Wire for std::ops::Range<usize> {
    fn put(&self, o: &mut Out) {
        (self.start, self.end).put(o);
    }
    fn get(i: &mut In<'_>) -> Option<Self> {
        let (start, end) = Wire::get(i)?;
        Some(start..end)
    }
}
wire_enum!(crate::opt::Atom {
    0 => Never,
    1 => Always,
    2 => Local(a),
    3 => Result(a, b),
});
wire_struct!(crate::opt::Produced { atom, proved });
wire_struct!(crate::opt::Site { callee, args });
wire_struct!(crate::opt::Writes { writes, sources });
wire_struct!(crate::opt::Values {
    params,
    locals,
    results,
    len,
    sites,
    ends,
    writes_read,
    writes,
    open
});
wire_struct!(crate::opt::Quiet {
    eligible,
    params,
    local_only,
    calls
});
wire_enum!(Edge {
    0 => Function(a),
    1 => VTable(a),
});
wire_struct!(super::memo::Summary {
    values,
    params,
    quiet,
    free,
    inlined,
    body,
    any_inlined,
    callees,
    records,
    added
});

/// A function's stored fields: all but its symbol tables, which are the
/// unit's, and its callees, which its body gives again.
pub(super) fn put_func(f: &Func, o: &mut Out) {
    let Func {
        symbols: _,
        target,
        labels,
        callees: _,
        name,
        params,
        results,
        locals,
        body,
        origins,
        origin_at,
        origin_item,
        origin_root,
        origins_before_opt,
        local_names,
        origin_args,
        statics,
        data_refs,
        count_origin_base,
        count_origins,
        count_sites,
        reason,
        names_counts,
        raw,
        at,
        inlined,
        coalesced,
        data_rank: _,
    } = f;
    if body
        .iter()
        .any(|ins| matches!(ins, Ins::VTable(k) if *k & super::LOCAL as usize == 0))
    {
        // Another vtable's number is the module's
        // ([`super::Module::in_order`]); a static object's of the unit's
        // own ([`super::Object`]) is the unit's.
        o.unstorable |= !o.linked;
    }
    target.memory64().put(o);
    labels.put(o);
    name.put(o);
    params.put(o);
    results.put(o);
    locals.put(o);
    body.put(o);
    origins.put(o);
    origin_at.put(o);
    origin_item.put(o);
    origin_root.put(o);
    origins_before_opt.put(o);
    local_names.put(o);
    origin_args.put(o);
    statics.put(o);
    data_refs.put(o);
    count_origin_base.put(o);
    count_origins.put(o);
    count_sites.put(o);
    reason.put(o);
    names_counts.put(o);
    raw.put(o);
    at.put(o);
    inlined.put(o);
    coalesced.put(o);
}

pub(super) fn get_func(i: &mut In<'_>, symbols: &Symbols) -> Option<Func> {
    let target = if bool::get(i)? {
        hd_base::WasmTarget::Wasm64
    } else {
        hd_base::WasmTarget::Wasm32
    };
    let mut f = Func {
        symbols: symbols.clone(),
        target,
        labels: Wire::get(i)?,
        callees: Vec::new(),
        name: Wire::get(i)?,
        params: Wire::get(i)?,
        results: Wire::get(i)?,
        locals: Wire::get(i)?,
        body: Wire::get(i)?,
        origins: Wire::get(i)?,
        origin_at: Wire::get(i)?,
        origin_item: Wire::get(i)?,
        origin_root: Wire::get(i)?,
        origins_before_opt: Wire::get(i)?,
        local_names: Wire::get(i)?,
        origin_args: Wire::get(i)?,
        statics: Wire::get(i)?,
        data_refs: Wire::get(i)?,
        count_origin_base: Wire::get(i)?,
        count_origins: Wire::get(i)?,
        count_sites: Wire::get(i)?,
        reason: Wire::get(i)?,
        names_counts: Wire::get(i)?,
        raw: Wire::get(i)?,
        at: Wire::get(i)?,
        inlined: Wire::get(i)?,
        coalesced: Wire::get(i)?,
        data_rank: crate::static_data::DataRank::Toolchain,
    };
    f.rebuild_callees();
    Some(f)
}

wire_enum!(super::Object {
    0 => Code(code),
    1 => Table(ask),
});

wire_struct!(super::TraitTable {
    at,
    from,
    names,
    shims
});

/// The version of the listings above: a stored unit of another version
/// is a miss. Bump it with any change to a listing or to what a unit
/// holds.
const VERSION: u32 = 31;

/// Unit `e`'s stored form and the types it names, or `None` for a unit
/// that is not stored: one the merge emits again in order, one whose
/// emission failed, or one that names something the module numbers (a
/// handle's vtable, a recursive boundary codec, a package host interface).
pub(crate) fn encode<E>(e: &Emitted<E>) -> Option<(Vec<u8>, Vec<Ty>)> {
    if e.unit.serial {
        return None;
    }
    let mut o = Out::default();
    put(e, &mut o);
    (!o.unstorable).then_some((o.w.bytes, o.tys))
}

/// Writes unit `e`, whose emission did not fail.
pub(super) fn put<E>(e: &Emitted<E>, o: &mut Out) {
    let Ok(f) = &e.f else {
        o.unstorable = true;
        return;
    };
    o.w.u32(VERSION);
    {
        let data = e.symbols.live();
        data.names.put(o);
        data.globals.put(o);
        data.signatures.put(o);
    }
    let Unit {
        defines,
        shims: _,
        shim_queue,
        edits,
        statics,
        labels,
        serial: _,
        objects,
        fn_object_at: _,
        reads: _,
    } = &e.unit;
    o.w.len_of(defines);
    for (id, g) in defines {
        id.put(o);
        put_func(g, o);
    }
    put_func(f, o);
    shim_queue.put(o);
    edits.put(o);
    statics.put(o);
    labels.put(o);
    objects.put(o);
}

/// The unit stored as `bytes`, whose types are `tys`, ready to merge;
/// `None` when the bytes are not a unit of this version.
pub(crate) fn decode<E>(bytes: &[u8], tys: &[Ty]) -> Option<Emitted<E>> {
    let i = &mut In {
        r: Reader::new(bytes),
        tys,
    };
    if i.r.u32() != VERSION {
        return None;
    }
    let symbols = Symbols::unit();
    {
        let names: Vec<Sym> = Wire::get(i)?;
        let globals: Vec<Global> = Wire::get(i)?;
        let signatures: Vec<(Vec<hd_layout::Val>, Vec<hd_layout::Val>)> = Wire::get(i)?;
        let mut data = symbols.live_mut();
        for s in names {
            let id = SymId(super::next_index(data.names.len(), super::LOCAL));
            data.ids.insert(s.clone(), id);
            data.names.push(s);
        }
        for g in globals {
            let id = GlobalId(super::next_index(data.globals.len(), super::LOCAL));
            data.global_ids.insert(g, id);
            data.globals.push(g);
        }
        for s in signatures {
            let id = SigId(super::next_index(data.signatures.len(), super::LOCAL));
            data.signature_ids.insert(s.clone(), id);
            data.signatures.push(s);
        }
    }
    let n = i.r.count();
    let mut defines = Vec::with_capacity(n);
    for _ in 0..n {
        let id = SymId::get(i)?;
        defines.push((id, get_func(i, &symbols)?));
    }
    let f = get_func(i, &symbols)?;
    let shim_queue: Vec<(Hash128, super::ShimRequest)> = Wire::get(i)?;
    let shims = shim_queue
        .iter()
        .map(|(shape, (_, kind, _, by_value, key))| ((*shape, *kind, *by_value), *key))
        .collect();
    let unit = Unit {
        defines,
        shims,
        shim_queue,
        edits: Wire::get(i)?,
        statics: Wire::get(i)?,
        labels: Wire::get(i)?,
        serial: false,
        objects: Wire::get(i)?,
        fn_object_at: hd_base::HashMap::default(),
        reads: std::cell::RefCell::default(),
    };
    (i.r.ok() && i.r.at_end()).then_some(Emitted {
        symbols,
        unit,
        f: Ok(f),
        cell: None,
    })
}

#[cfg(feature = "testing")]
#[path = "../../tests/support/unit_wire.rs"]
pub(crate) mod tests;
