//! The full TIR (`crates/hd_tir/DESIGN.md` §4.13.11; `docs/compiler/data-structures.md` §3.18):
//! the instruction catalog with its operand schema, the body columns, the
//! `TirBuilder` API, a text printer, a text parser that round-trips,
//! and the verifier.
//!
//! Constants: `Ref::konst(i)` names row `i` of the body's own constant
//! column (`consts`), so a body and its TIR hash need no run-wide table.

use hd_base::SliceSort as _;

use hd_base::{DefId, LocalId, NodeIdx, Range32, SubId, Symbol};
use hd_types::{Ty, TyList};

#[cfg(any(test, feature = "testing"))]
mod builder;
mod nest;
mod slots;
mod topo;
mod view;
#[cfg(any(test, feature = "testing"))]
pub use builder::TirBuilder;
pub(crate) use nest::Nest;
pub use slots::Loc;
pub use slots::Word;
pub use slots::slot_words;
pub use slots::{Operand, Role, operands, slots};
pub use topo::Topology;
pub use view::Root;

pub const NONE: u32 = u32::MAX;

/// An instruction index in its body.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Inst(pub u32);

/// A value: bit 31 clear, an instruction's value; set, a row of the
/// body's `consts` (bits 0..30).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Ref(pub u32);

impl Ref {
    pub const CONST_BIT: u32 = 1 << 31;
    #[must_use]
    pub const fn konst(index: u32) -> Ref {
        Ref(index | Self::CONST_BIT)
    }
    #[must_use]
    pub const fn as_inst(self) -> Option<Inst> {
        if self.0 & Self::CONST_BIT == 0 {
            Some(Inst(self.0))
        } else {
            None
        }
    }
}

macro_rules! tags {
    (@inert inert) => { true };
    (@inert flows) => { false };
    ($( $tag:ident = $code:literal : $a:ident, $b:ident, $walk:ident ;)*) => {
        /// The instruction catalog (§4.13.11, "Instruction Catalog").
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #[repr(u8)]
        pub enum Tag { $($tag = $code,)* }

        impl Tag {
            pub(crate) const ALL: &'static [Tag] = &[$(Tag::$tag,)*];
            // Explicit codes follow LLVM's Instruction.def: removing an
            // operation does not renumber a live operation's wire encoding.
            const TABLE_LEN: usize = {
                let mut end = 0;
                $(if $code >= end { end = $code + 1; })*
                end
            };
            pub(crate) const fn from_u32(code: u32) -> Option<Self> {
                match code {
                    $($code => Some(Self::$tag),)*
                    _ => None,
                }
            }
            #[must_use]
            pub const fn name(self) -> &'static str {
                match self { $(Tag::$tag => stringify!($tag),)* }
            }
            /// The operand schema of the two data words (§4.13.11, "Four kinds of reference").
            #[must_use]
            pub const fn operands(self) -> (Op, Op) {
                match self { $(Tag::$tag => (Op::$a, Op::$b),)* }
            }
        }
    };
}

impl Tag {
    /// Whether this is a call of a known callee, `Call` or `Await`, whose
    /// first record names it ([`Body::callee`]).
    #[must_use]
    pub fn is_call(self) -> bool {
        matches!(self, Tag::Call | Tag::Await)
    }

    /// Whether this is a call that may carry call-loan rows
    /// ([`Body::loan_slots`], invariant 16): `Call`, `CallValue`, or an
    /// awaited one.
    #[must_use]
    pub fn takes_call_loans(self) -> bool {
        matches!(
            self,
            Tag::Call | Tag::CallValue | Tag::Await | Tag::AwaitValue
        )
    }
}

/// What a data word means. `Values`, `Blocks` and `Record` point at a
/// record in `extra`: a length word, then that many words. `Place` is a
/// place word ([`place`]): a bare local, or a place record in `extra`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    None,
    Value,
    /// An instruction identity, not an evaluated value or a block to run.
    Inst,
    Block,
    Label,
    Meta,
    Values,
    Blocks,
    Record,
    Place,
}

tags! {
    // values: a local or a top-level binding is read with `Read`
    ItemRef = 0: Meta, Record, inert;
    ProviderGet = 1: Meta, None, inert;
    Hole = 2: Meta, None, inert;
    Poison = 3: None, None, inert;
    // operators and calls
    Prim = 4: Meta, Values, inert;
    And = 5: Value, Block, inert;
    Or = 6: Value, Block, inert;
    Call = 7: Record, Values, inert;
    CallValue = 8: Value, Values, inert;
    Is = 10: Value, Value, inert;
    Intrinsic = 12: Meta, Record, flows;
    DefaultCall = 13: Record, Values, inert;
    Coerce = 14: Value, Record, inert;
    // suspension
    Await = 15: Record, Values, inert;
    AwaitValue = 16: Value, Values, inert;
    AwaitAll = 17: None, Values, inert;
    // data and closures
    NewStruct = 20: None, Values, flows;
    CopyStruct = 21: Value, Record, flows;
    NewVariant = 22: Meta, Values, flows;
    NewTuple = 23: Value, Values, flows;
    Closure = 26: Meta, Record, inert;
    // references (`crates/hd_tir/DESIGN.md` §4.13.11, "References"): a
    // reference converted to a trait value reference, which its block
    // builds, and a reference's identity
    RefDyn = 27: Block, None, inert;
    RefIdentity = 28: Value, None, inert;
    // places (`crates/hd_tir/DESIGN.md` §4.13.11, "Places"): a is a place
    // word
    Read = 29: Place, Meta, flows;
    Store = 30: Place, Value, flows;
    Ref = 31: Place, Meta, flows;
    // ownership (`docs/compiler/tir-v2.md`, "Ownership statements"): the
    // ownership passes write these after decoding, never the checker; a
    // is a place word. `FlagSet` and `FlagClear` set and clear the drop
    // flag local in b of the move path in a (`own::drop_flags`). `Box`
    // makes local a's cell where its scope starts, b its kind and whether
    // it starts clear (`pkg.own.storage`).
    Drop = 32: Place, None, inert;
    FlagSet = 34: Place, Meta, inert;
    FlagClear = 35: Place, Meta, inert;
    Box = 36: Meta, Meta, inert;
    // providers
    With = 37: Record, Block, flows;
    ContextNew = 38: Record, None, flows;
    // control flow and cleanup. A `Scope`'s b is its cleanup suites,
    // `NONE` only on a dispose suite's copy ([`Body::is_suite`]).
    Block = 40: Record, Value, inert;
    Scope = 41: Block, Blocks, inert;
    Defer = 42: Meta, None, inert;
    If = 43: Value, Blocks, inert;
    Loop = 44: Block, Block, inert;
    Break = 45: Label, Value, inert;
    Continue = 46: Label, None, inert;
    Return = 47: Value, Meta, inert;
    Unreachable = 48: None, None, inert;
    // matching
    Match = 49: Value, Blocks, inert;
    SwitchTag = 50: Value, Record, inert;
    SwitchInt = 51: Value, Record, inert;
    Guard = 54: Block, Blocks, inert;
    ToArm = 55: Meta, None, inert;
    // ownership: a pointer loan's end, at the last use of a reference that
    // counts nothing; a is the holder's place word. The compiler build key
    // keeps the cached encoding paired with its instruction catalog.
    LoanEnd = 56: Place, None, inert;
    // Counts: target instruction identity plus one shared descriptor.
    Retain = 57: Inst, Record, inert;
    Release = 58: Inst, Record, inert;
    // Run-time pointer loans (`docs/compiler/ownership.md`, "Pointer
    // Loans"), which the checker places from its lifetime regions:
    // `LoanBegin` takes the loans of site a (a `Ref`, a lent argument or a call result),
    // named as an instruction, not used as a value, so no pass counts it
    // as a use; b a [`loan_word`];
    // `LoanClose` ends the loans of the `LoanBegin` a names, after the
    // last use of every value and local whose region holds them.
    // b is NONE to release, loan_word::TRANSFER to pass to the caller.
    LoanBegin = 60: Inst, Meta, inert;
    LoanClose = 61: Inst, Meta, inert;
    // `OwnLoans` uses the own-loan counter local its place a names
    // ([`loan_word::COUNTER_SHIFT`]) where a loan through its pointer
    // begins or closes or an access through it is checked, so the passes
    // keep the counter, and a suspending body's frame, until then.
    OwnLoans = 62: Place, None, inert;
    // A `std.simd` vector operation (docs/compiler/lowering-catalog.md, SIMD
    // "TIR"): a is its [`VecOp`], b its operands. A
    // lane-wise operation is a `Prim` on vector operands instead.
    Vector = 63: Meta, Values, inert;
}

/// The operations of the `Vector` tag (the `Meta` word of a `Vector`
/// instruction): each `std.simd` intrinsic that is no lane-wise `Prim`,
/// one per `@intrinsic("simd_...")` key. Its operands are the intrinsic's
/// arguments in order, the receiver first; its type is the call's
/// result. Each has an hd reference body in `std.simd`; a backend maps it
/// to an instruction or a fixed sequence, and decides nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum VecOp {
    /// `(T) -> Simd`: every lane the value. With `Lane` and `WithLane`,
    /// the memory form itself: no reference body.
    Splat,
    /// `(Simd, usize) -> T`.
    Lane,
    /// `(Simd, usize, T) -> Simd`.
    WithLane,
    /// `(&List[T], usize) -> Simd`: one bounds check, one load.
    Load,
    /// `(string, usize) -> Simd[u8, N]`.
    LoadStr,
    /// `(Simd, &mut List[T], usize)`: one bounds check, one store.
    Store,
    /// `(T, ...) -> Simd`: a vector of `N` constant lanes.
    Const,
    /// `(Simd[u8, 16], Simd[u8, N]) -> Simd[u8, N]`.
    Lookup16,
    /// `(Simd, Simd[u8, N]) -> Simd`.
    SwizzleDyn,
    /// `(Simd) -> Simd`, indices made from `N`.
    Reverse,
    /// `(Simd, Simd) -> (Simd, Simd)`.
    Interleave,
    /// `(Simd[T, N]) -> Simd[U, M]` of the same size.
    Bitcast,
    /// `(Simd) -> T`, each as the halves tree.
    ReduceSum,
    ReduceMin,
    ReduceMax,
    /// `(Mask) -> bool`.
    Any,
    All,
    /// `(Mask) -> usize?`.
    FirstSet,
    /// `(Mask) -> u64`.
    ToBitmask,
    /// `(Mask) -> usize`.
    Count,
    /// `(Mask) -> MaskLanes`.
    SetLanes,
    /// `(usize) -> Mask`.
    FirstN,
    /// `(bool) -> Mask`.
    MaskSplat,
    /// `(Mask, usize) -> bool`.
    Test,
    /// `(Mask[T, N]) -> Mask[U, N]`.
    CastMask,
    /// `(Simd[u8, 16]) -> Simd[u16, 8]`, `(Simd[u16, 8]) -> Simd[u32, 4]`.
    SumPairs,
    /// `(Simd[u8, 16]) -> (Simd[i16, 8], Simd[i16, 8])`.
    Widen,
    /// `(Simd[i16, 8], Simd[i16, 8]) -> Simd[i32, 4]`.
    DotPairs,
    /// `(V, usize) -> P`, `simd_legalize`'s alone: register piece `k`
    /// (a constant) of vector `V`, 16 bytes; a narrower `V`'s lanes past
    /// its own are dead.
    Piece,
    /// `(P, ...) -> V`, `simd_legalize`'s alone: the vector of the pieces,
    /// in order; a narrower `V` keeps the first piece's first lanes.
    Join,
}

impl VecOp {
    /// Each operation with its `@intrinsic` key.
    const TABLE: [(VecOp, &'static str); 30] = [
        (VecOp::Splat, "simd_splat"),
        (VecOp::Lane, "simd_lane"),
        (VecOp::WithLane, "simd_with_lane"),
        (VecOp::Load, "simd_load"),
        (VecOp::LoadStr, "simd_load_str"),
        (VecOp::Store, "simd_store"),
        (VecOp::Const, "simd_const"),
        (VecOp::Lookup16, "simd_lookup16"),
        (VecOp::SwizzleDyn, "simd_swizzle_dyn"),
        (VecOp::Reverse, "simd_reverse"),
        (VecOp::Interleave, "simd_interleave"),
        (VecOp::Bitcast, "simd_bitcast"),
        (VecOp::ReduceSum, "simd_reduce_sum"),
        (VecOp::ReduceMin, "simd_reduce_min"),
        (VecOp::ReduceMax, "simd_reduce_max"),
        (VecOp::Any, "simd_any"),
        (VecOp::All, "simd_all"),
        (VecOp::FirstSet, "simd_first_set"),
        (VecOp::ToBitmask, "simd_to_bitmask"),
        (VecOp::Count, "simd_count"),
        (VecOp::SetLanes, "simd_set_lanes"),
        (VecOp::FirstN, "simd_first_n"),
        (VecOp::MaskSplat, "simd_mask_splat"),
        (VecOp::Test, "simd_test"),
        (VecOp::CastMask, "simd_cast_mask"),
        (VecOp::SumPairs, "simd_sum_pairs"),
        (VecOp::Widen, "simd_widen"),
        (VecOp::DotPairs, "simd_dot_pairs"),
        (VecOp::Piece, "legal_piece"),
        (VecOp::Join, "legal_join"),
    ];

    /// The bit of a `Vector` operation word that says a proof cleared
    /// its bounds check (`pkg.opt.prove`): a load's, a store's or a
    /// lane index's. [`VecOp::from_u32`] reads the operation past it.
    pub(crate) const UNCHECKED: u32 = 1 << 31;

    #[must_use]
    pub fn from_u32(v: u32) -> Option<Self> {
        Self::TABLE
            .get((v & !Self::UNCHECKED) as usize)
            .map(|row| row.0)
    }

    /// Whether operation word `v` has its bounds check cleared.
    #[must_use]
    pub fn unchecked(v: u32) -> bool {
        v & Self::UNCHECKED != 0
    }

    /// The operation an `@intrinsic(key)` declaration names: one prefix
    /// test for any other intrinsic. `Piece` and `Join` have no key.
    #[must_use]
    pub(crate) fn from_key(key: &str) -> Option<Self> {
        key.starts_with("simd_")
            .then(|| Self::TABLE.iter().find(|row| row.1 == key))
            .flatten()
            .map(|row| row.0)
    }

    /// The `@intrinsic` key, which the printers show without its `simd_`.
    #[must_use]
    pub fn key(self) -> &'static str {
        Self::TABLE[self as usize].1
    }
}

/// The kind word of a `LoanBegin`.
pub mod loan_word {
    /// A begin taking the guard of a dependent call result.
    pub const RESULT: u32 = 4;
    /// A close handing its active guard to the caller, instead of ending it.
    pub const TRANSFER: u32 = 8;
}

pub mod count;

/// `Prim` operators (the `Meta` word of a `Prim` instruction).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum PrimOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Neg,
    And,
    Or,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    /// Logical or bitwise not: `!b` on `bool`, `~n` on an integer.
    Not,
    /// A numeric conversion to the instruction's type (`i64(x)`).
    Conv,
    /// `a ** b`: checked integer power with an unsigned exponent, or the
    /// IEEE 754 `pow` of two floats (`expr.power.*`).
    Pow,
    /// Lane-wise, on `std.simd` vectors: the lesser and the greater by
    /// the lane type, `+` and `-` held at the lane type's bounds, and
    /// `(mask, if_true, if_false)` lane by lane. `Select` is also scalar,
    /// `(bool, if_true, if_false)`, which `pkg.opt.select` writes.
    Min,
    Max,
    SatAdd,
    SatSub,
    Select,
}

impl PrimOp {
    pub(crate) const ALL: [PrimOp; 27] = [
        PrimOp::Add,
        PrimOp::Sub,
        PrimOp::Mul,
        PrimOp::Div,
        PrimOp::Rem,
        PrimOp::Eq,
        PrimOp::Ne,
        PrimOp::Lt,
        PrimOp::Le,
        PrimOp::Gt,
        PrimOp::Ge,
        PrimOp::Neg,
        PrimOp::And,
        PrimOp::Or,
        PrimOp::BitAnd,
        PrimOp::BitOr,
        PrimOp::BitXor,
        PrimOp::Shl,
        PrimOp::Shr,
        PrimOp::Not,
        PrimOp::Conv,
        PrimOp::Pow,
        PrimOp::Min,
        PrimOp::Max,
        PrimOp::SatAdd,
        PrimOp::SatSub,
        PrimOp::Select,
    ];
    /// The bit of a `Prim` operator word that says a proof showed both
    /// operands of a signed `/` or `%` nonnegative (`pkg.opt.prove`'s
    /// `signs`, #2922): the quotient and remainder are then the unsigned
    /// ones, so a backend divides unsigned, with no sign correction and
    /// no `MIN / -1` test. [`PrimOp::from_u32`] reads the operator past
    /// it and past [`PrimOp::EXACT`].
    pub(crate) const NONNEG: u32 = 1 << 31;
    /// The bit of a `Prim` operator word that says a range proof showed
    /// the exact result of an integer `+`, `-`, `*` or unary `-` within
    /// its type (`pkg.opt.prove`'s `signs`, #3370), as LLVM's `nsw` and
    /// `nuw` flags do: a checked build then needs no overflow test
    /// (`types.arith.checked`), and the native operation is exact.
    pub(crate) const EXACT: u32 = 1 << 30;

    #[must_use]
    pub fn from_u32(v: u32) -> Option<Self> {
        Self::ALL
            .get((v & !(Self::NONNEG | Self::EXACT)) as usize)
            .copied()
    }

    /// Whether operator word `v` is an integer `+`, `-`, `*` or unary `-`
    /// a proof showed exact ([`PrimOp::EXACT`]).
    #[must_use]
    pub fn exact(v: u32) -> bool {
        v & Self::EXACT != 0
            && matches!(
                Self::from_u32(v),
                Some(Self::Add | Self::Sub | Self::Mul | Self::Neg)
            )
    }

    /// Whether operator word `v` is a division a proof gave nonnegative
    /// operands.
    #[must_use]
    pub fn nonneg(v: u32) -> bool {
        v & Self::NONNEG != 0 && matches!(Self::from_u32(v), Some(Self::Div | Self::Rem))
    }

    /// The lane-wise operator a `std.simd` method's `@intrinsic` key
    /// names: a call of it is this `Prim` on vector operands.
    #[must_use]
    pub(crate) fn from_simd_key(key: &str) -> Option<Self> {
        Some(match key.strip_prefix("simd_")? {
            "eq" => PrimOp::Eq,
            "ne" => PrimOp::Ne,
            "lt" => PrimOp::Lt,
            "le" => PrimOp::Le,
            "gt" => PrimOp::Gt,
            "ge" => PrimOp::Ge,
            "min" => PrimOp::Min,
            "max" => PrimOp::Max,
            "saturating_add" => PrimOp::SatAdd,
            "saturating_sub" => PrimOp::SatSub,
            "cast" => PrimOp::Conv,
            "select" => PrimOp::Select,
            _ => return None,
        })
    }
}

/// Whether `@intrinsic(key)` is a `std.simd` operation: a `Vector` or a
/// lane-wise `Prim`, never a call, whose hd body is its reference body.
#[must_use]
pub fn simd_key(key: &str) -> bool {
    VecOp::from_key(key).is_some() || PrimOp::from_simd_key(key).is_some()
}

/// Built-in operations (the `Meta` word of an `Intrinsic` instruction):
/// the indexing, concatenation and equality of `string`, calls of
/// `@intrinsic` std functions, and the ownership passes' own operations.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum IntrinsicOp {
    StrIndex,
    /// `a + b` on two strings.
    StrConcat,
    /// `a == b` on two strings.
    StrEq,
    /// A call of an `@intrinsic` std function whose body is the compiler's.
    Item,
    /// `(l) -> bool`, `l` a constant: whether this instance owns its
    /// parameter local `l`, a link-time fact (the whole-program lends);
    /// a lent parameter's drop flag starts false (`own::drop_flags`).
    ParamOwned,
    /// `(place) -> bool`, the place word a constant: whether the drop
    /// slot of the place's node holds, the node and all under it whole,
    /// in the cell its root local lives in or the memory a `Deref` at its
    /// start reaches (the backend's slot layout, `pkg.own.elaborate`).
    CellFlag,
    /// `()`: the place the `Read move` right before it (past its counts)
    /// took, left empty: zeros where its values were, its enums still
    /// reading their variants (`pkg.own.elaborate`).
    Empty,
    /// Internal pure mapping from an enum's logical variant to an integer.
    /// Its value record is `selfhost/src/tir/tag_map.hd`'s, not a language intrinsic.
    TagMap,
}

impl IntrinsicOp {
    pub(crate) const ALL: [IntrinsicOp; 8] = [
        IntrinsicOp::StrIndex,
        IntrinsicOp::StrConcat,
        IntrinsicOp::StrEq,
        IntrinsicOp::Item,
        IntrinsicOp::ParamOwned,
        IntrinsicOp::CellFlag,
        IntrinsicOp::Empty,
        IntrinsicOp::TagMap,
    ];

    /// The bit of a `StrIndex` operation word that says a proof showed
    /// the index below the string's length (`selfhost/src/opt/known_variant`): a
    /// backend writes no bounds check. [`IntrinsicOp::from_u32`] reads the
    /// operation past it.
    pub(crate) const IN_RANGE: u32 = 1 << 31;

    #[must_use]
    pub fn from_u32(v: u32) -> Option<Self> {
        Self::ALL.get((v & !Self::IN_RANGE) as usize).copied()
    }
}

/// Coercion kinds (§4.13.11 "Coercion kinds"; `crates/hd_check/DESIGN.md` (type checking) §4.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Coercion {
    Never,
    Weaken,
    Variance,
    WrapSome,
    RowSubsume,
    // Wire tags 5 and 6 are retired; preserve the surviving encodings.
    Supertrait = 7,
    SuspendFnToCtor,
    /// A least-common-type site's reserved slot whose value already has
    /// the site's type (`crates/hd_check/DESIGN.md` §4.3 step 6).
    Identity,
    /// `&S` or `&mut S` to a trait value `Tr` where `S: Tr`: the payload is
    /// the reference itself, and the dispatch table reads or passes it per
    /// method (`crates/hd_wasm/DESIGN.md` §15.2, "Trait value references").
    RefToTraitValue,
    /// A trait value reference `&dyn K` or `&mut dyn K` installed as the
    /// provider of a key `K` whose trait has a `&self` or `&mut self`
    /// method: the provider is the trait value `K` whose payload is the
    /// reference itself (`crates/hd_wasm/DESIGN.md` §15.2, "Providers of
    /// reference traits").
    RefAsProvider,
    /// The inverse of `RefAsProvider` at `$.use(K)`: the provider's payload
    /// read back as the trait value reference.
    ProviderAsRef,
    /// A checked function-row wrapper. Evidence is an interned type list
    /// of flat `(required key K, whole supplier H)` pairs, not SSA values.
    /// Unlike `RowSubsume`, this allocates a new callable environment.
    RowAdapt = 13,
    /// A value of a closure's own type to its signature's function value
    /// (`fn.closure.coerce`): a new closure object whose payload is the
    /// value's image, which takes the value's counts.
    ClosureToFn = 14,
}

/// The evidence word of a `ClosureToFn` coercion whose object lives in
/// the maker's frame ([`Body::closure_to_frame_fn`]); the checker writes
/// `NONE`.
pub(crate) const CLOSURE_IN_FRAME: u32 = 1;

/// A callee's choice: two words, a kind and a full 32-bit value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ChoiceKind {
    Impl,
    Bound,
    TraitValue,
    Builtin,
}

impl ChoiceKind {
    #[must_use]
    pub(crate) fn from_u32(v: u32) -> Option<Self> {
        [
            ChoiceKind::Impl,
            ChoiceKind::Bound,
            ChoiceKind::TraitValue,
            ChoiceKind::Builtin,
        ]
        .get(v as usize)
        .copied()
    }
}

/// A callee record in `extra`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Callee {
    Item {
        def: DefId,
        targs: TyList,
    },
    TraitMethod {
        trait_: DefId,
        method: DefId,
        self_ty: Ty,
        targs: TyList,
        choice: (ChoiceKind, u32),
    },
}

impl Callee {
    /// Decodes a callee record's words.
    #[must_use]
    pub fn from_words(w: &[u32]) -> Option<Callee> {
        match w {
            [0, def, targs] => Some(Callee::Item {
                def: DefId::from_raw(*def),
                targs: TyList(*targs),
            }),
            [1, trait_, method, self_ty, targs, kind, value] => Some(Callee::TraitMethod {
                trait_: DefId::from_raw(*trait_),
                method: DefId::from_raw(*method),
                self_ty: Ty(*self_ty),
                targs: TyList(*targs),
                choice: (ChoiceKind::from_u32(*kind)?, *value),
            }),
            _ => None,
        }
    }

    #[must_use]
    pub fn words(&self) -> Vec<u32> {
        match self {
            Callee::Item { def, targs } => vec![0, def.raw(), targs.0],
            Callee::TraitMethod {
                trait_,
                method,
                self_ty,
                targs,
                choice,
            } => {
                vec![
                    1,
                    trait_.raw(),
                    method.raw(),
                    self_ty.0,
                    targs.0,
                    choice.0 as u32,
                    choice.1,
                ]
            }
        }
    }
}

/// Providers of a call: pairs or an explicit context (3 words).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Providers {
    None,
    Pairs(Range32),
    Context(Ref),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum BodyKind {
    Fn,
    Init,
    TestCase,
    Fact,
    Default,
    DeriveInstance,
    /// A structure handle's body (`annot.handle.constants`): no
    /// parameter, and its value is built once per instance, on the first
    /// call, then returned again by every later call.
    Handle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum CaptureMode {
    Copy,
    Move,
    Shared,
    /// A `Shared` capture whose cell may live in a slot of the maker's
    /// frame (`pkg.own.frame.plan_cells`): the closure never outlives the frame,
    /// and the ownership passes keep the local alive over every use of
    /// the closure.
    Frame,
}

impl CaptureMode {
    /// Whether the closure shares the local through a cell: `Shared` or
    /// `Frame`.
    #[must_use]
    pub fn shares(self) -> bool {
        matches!(self, Self::Shared | Self::Frame)
    }
}

/// Where a local lives when not in Wasm locals (`Body::storage`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Storage {
    /// A slot of the function's frame on the local stack (§23.38).
    Slot,
    /// A counted cell object.
    Cell,
    /// Static data with a zero count word: a cell of a body that runs once
    /// per instance and whose value lives as long as the program.
    Static,
}

impl Storage {
    /// Its name in the text form.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Slot => "slot",
            Self::Cell => "cell",
            Self::Static => "static",
        }
    }
}

/// The place encoding (`docs/compiler/tir-v2.md`, "Encoding, wire format
/// and caching"). A place operand is one data word ([`Op::Place`]): with
/// [`BARE_LOCAL`](place::BARE_LOCAL) set, a bare local `$n` in bits 0 to
/// 30, with no record; clear, the offset of a place record in `extra`:
/// `[len, root kind, root word, (root word 2), projection word ...]`.
/// A record is immutable, so instructions may share one.
pub mod place {
    /// The place word is a bare local, not a record offset.
    pub const BARE_LOCAL: u32 = 1 << 31;
    /// Root word: a `LocalId`.
    pub const ROOT_LOCAL: u32 = 0;
    /// Root words: a top-level binding's `DefId`, then its `Ty` (ID
    /// words, which the wire form remaps).
    pub(crate) const ROOT_GLOBAL: u32 = 1;
    /// Root word: a `Ref`, an instruction's value or a constant.
    pub const ROOT_VALUE: u32 = 2;
    /// Root word: a `Ref` to a `std.rt.memory.Ptr[T]` value; the place is
    /// the value of `T` at its address.
    pub(crate) const ROOT_PTR: u32 = 4;
    /// A projection word's kind, its top two bits.
    pub(crate) const PROJ_KIND: u32 = 3 << 30;
    /// A projection word's payload, bits 0 to 29.
    pub(crate) const PROJ_INDEX: u32 = (1 << 30) - 1;
    /// A struct field or tuple element, by declaration index.
    pub const PROJ_FIELD: u32 = 0;
    /// A dereference; no payload.
    pub const PROJ_DEREF: u32 = 1 << 30;
    // Kind `2 << 30` was the builtin list's element; it stays unused.
    /// An enum variant's payload, by variant declaration index (stage 2).
    pub const PROJ_VARIANT: u32 = 3 << 30;
}

/// Where a place starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PlaceRoot {
    /// A parameter, binding or hidden local of the body: `$n`.
    Local(LocalId),
    /// A top-level binding and its type: `@def:ty`.
    Global(DefId, Ty),
    /// An instruction's value or a constant: `%n`. Read-only unless a
    /// dereference follows.
    Value(Ref),
    /// The value a pointer value addresses (`std.rt.memory.Ptr[T]`):
    /// `ptr %n`. A `Read` of it moves the value out, and a `Store` into it
    /// drops nothing (`module.rt.ptr.read`, `module.rt.ptr.write.over`).
    Ptr(Ref),
}

/// One step of a place, read left to right.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Proj {
    /// A struct field or tuple element, by declaration index: `.k`.
    Field(u32),
    /// The place a reference value refers to: `*`.
    Deref,
    /// The payload of an enum value known to be that variant, by
    /// declaration index: `as .k`.
    Variant(u32),
}

/// A place: a root and its projections (`docs/compiler/tir-v2.md`,
/// "Places"). [`TirBuilder::place`] encodes one and
/// [`Body::decode_place`] decodes one.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Place {
    pub root: PlaceRoot,
    pub proj: Vec<Proj>,
}

impl Place {
    /// A bare local, `[$n]`.
    #[must_use]
    pub(crate) fn local(l: LocalId) -> Place {
        Place {
            root: PlaceRoot::Local(l),
            proj: vec![],
        }
    }

    /// The place record's words after its length word; `None` for a bare
    /// local, which has no record.
    #[must_use]
    pub fn words(&self) -> Option<Vec<u32>> {
        use place::{
            PROJ_DEREF, PROJ_FIELD, PROJ_INDEX, PROJ_VARIANT, ROOT_GLOBAL, ROOT_LOCAL, ROOT_PTR,
            ROOT_VALUE,
        };
        let mut w = match self.root {
            PlaceRoot::Local(_) if self.proj.is_empty() => return None,
            PlaceRoot::Local(l) => vec![ROOT_LOCAL, l.raw()],
            PlaceRoot::Global(d, t) => vec![ROOT_GLOBAL, d.raw(), t.0],
            PlaceRoot::Value(r) => vec![ROOT_VALUE, r.0],
            PlaceRoot::Ptr(r) => vec![ROOT_PTR, r.0],
        };
        for p in &self.proj {
            match *p {
                Proj::Field(k) => w.push(PROJ_FIELD | (k & PROJ_INDEX)),
                Proj::Deref => w.push(PROJ_DEREF),
                Proj::Variant(k) => w.push(PROJ_VARIANT | (k & PROJ_INDEX)),
            }
        }
        Some(w)
    }
}

/// The text form: `[*$0 .1 as .2]`. Dereferences right after the root
/// are written before it, later ones as `*` after the projection they
/// follow; fields and variants by index; a constant value as `%cK` (row
/// `K` of `consts`); a global root as `@def:ty`.
impl std::fmt::Display for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let value = |r: Ref| match r.as_inst() {
            Some(i) => format!("%{}", i.0),
            None => format!("%c{}", r.0 & !Ref::CONST_BIT),
        };
        let lead = self.proj.iter().take_while(|p| **p == Proj::Deref).count();
        f.write_str("[")?;
        f.write_str(&"*".repeat(lead))?;
        match self.root {
            PlaceRoot::Local(l) => write!(f, "${}", l.raw())?,
            PlaceRoot::Global(d, t) => write!(f, "@{}:{}", d.raw(), t.0)?,
            PlaceRoot::Value(r) => f.write_str(&value(r))?,
            PlaceRoot::Ptr(r) => write!(f, "ptr {}", value(r))?,
        }
        for p in &self.proj[lead..] {
            match *p {
                Proj::Field(k) => write!(f, " .{k}")?,
                Proj::Deref => f.write_str(" *")?,
                Proj::Variant(k) => write!(f, " as .{k}")?,
            }
        }
        f.write_str("]")
    }
}

#[cfg(test)]
impl std::str::FromStr for Place {
    type Err = String;

    /// Parses the text form [`Place`]'s `Display` writes.
    fn from_str(s: &str) -> Result<Place, String> {
        let bad = || format!("bad place `{s}`");
        let inner = s
            .strip_prefix('[')
            .and_then(|x| x.strip_suffix(']'))
            .ok_or_else(bad)?;
        let num = |t: &str| t.parse::<u32>().map_err(|_| bad());
        let value = |t: &str| match t.strip_prefix("%c") {
            Some(k) => num(k).map(Ref::konst),
            None => t.strip_prefix('%').ok_or_else(bad).and_then(num).map(Ref),
        };
        let mut toks = inner.split_whitespace();
        let mut first = toks.next().ok_or_else(bad)?;
        let ptr = first == "ptr";
        if ptr {
            first = toks.next().ok_or_else(bad)?;
        }
        let root_text = first.trim_start_matches('*');
        let lead = first.len() - root_text.len();
        let root = match root_text.as_bytes().first() {
            Some(b'$') => PlaceRoot::Local(LocalId::from_raw(num(&root_text[1..])?)),
            Some(b'@') => {
                let (d, t) = root_text[1..].split_once(':').ok_or_else(bad)?;
                PlaceRoot::Global(DefId::from_raw(num(d)?), Ty(num(t)?))
            }
            Some(b'%') if ptr => PlaceRoot::Ptr(value(root_text)?),
            Some(b'%') => PlaceRoot::Value(value(root_text)?),
            _ => return Err(bad()),
        };
        if ptr && !matches!(root, PlaceRoot::Ptr(_)) {
            return Err(bad());
        }
        let mut proj = vec![Proj::Deref; lead];
        while let Some(t) = toks.next() {
            proj.push(if t == "*" {
                Proj::Deref
            } else if t == "as" {
                let k = toks.next().and_then(|k| k.strip_prefix('.'));
                Proj::Variant(num(k.ok_or_else(bad)?)?)
            } else if let Some(k) = t.strip_prefix('.') {
                Proj::Field(num(k)?)
            } else {
                return Err(bad());
            });
        }
        Ok(Place { root, proj })
    }
}

/// The data word b of a `Ref` (`docs/compiler/tir-v2.md`, "Reads, stores
/// and references").
pub mod ref_word {
    /// `&mut`; clear for `&`.
    pub const MUT: u32 = 1;
    /// Set by the move pass ("Move" rule 4): a `Ref` of a whole local at
    /// its last access takes the local's count of its cell, and leaves the
    /// local empty. The checker never sets it (invariant 22).
    pub const TAKES: u32 = 2;
    /// Set by the checker: the `Ref` makes a local reference, `&T` or
    /// `&mut T`, or the address a `&self` or `&mut self` receiver takes,
    /// which never outlives its use
    /// (spec/lang/13-values-and-references.md#local-references).
    pub const LOCAL: u32 = 8;
    /// Set by insertion: a `Ref` of the storage of a frame local, one that
    /// the passes keep alive over every use of a value that may point into
    /// it, so the backend may keep it in a slot of the function's frame
    /// (`crates/hd_wasm/DESIGN.md` §23.38). Its count is never
    /// taken (`TAKES`). The checker never sets it (invariant 22).
    pub const FRAME: u32 = 16;
    // Bit 32 was the builtin list's pinned element reference; unused.
    /// Set by insertion: a `LOCAL` argument of a suspending call made cold
    /// whose frame only awaits in the caller's root
    /// (`pkg.own.lent`, #1355). The passes keep its local alive over those
    /// awaits, so the backend builds that frame with no count of the
    /// local's object (`Part::Lent`). The checker never sets it
    /// (invariant 22).
    pub const LENT: u32 = 64;
    // Bit 128 was an argument the backend passes by value; unused.
}

/// How a `Read` reads its place (its `Meta` word b;
/// `docs/compiler/tir-v2.md`, "Read modes"). The checker marks each read
/// `copy`, `move` or `borrow` ([`marks`]), as a pass that makes one does;
/// the ownership passes (stage 2) keep the marks, and may only lend or
/// move a `copy` of a `Copy` value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum ReadMode {
    /// Unmarked: a read the checker builds, before it marks it
    /// ([`marks`]). None reaches the ownership passes.
    Use,
    /// One more count of each counted leaf; the place is unchanged.
    Copy,
    /// The place's own count; the place is empty afterwards.
    Move,
    /// No count; the place must not change while the value lives.
    Borrow,
}

impl ReadMode {
    pub(crate) const ALL: [ReadMode; 4] = [
        ReadMode::Use,
        ReadMode::Copy,
        ReadMode::Move,
        ReadMode::Borrow,
    ];
    #[must_use]
    pub fn from_u32(v: u32) -> Option<Self> {
        Self::ALL.get(v as usize).copied()
    }
}

/// Local flags (u16): READ | ASSIGNED | MUTATED | CAPTURED | `CAPTURED_ASSIGNED` | PARAM.
pub mod local_flags {
    pub const READ: u16 = 1;
    pub const ASSIGNED: u16 = 2;
    pub const MUTATED: u16 = 4;
    pub const CAPTURED: u16 = 8;
    pub const CAPTURED_ASSIGNED: u16 = 16;
    pub const PARAM: u16 = 32;
    /// A `:=` binding, which `=` cannot reassign.
    pub const SHORT: u16 = 64;
    /// A parameter of the function whose default is being checked, at or
    /// after the default's own: named, but not yet visible
    /// (`fn.default.later-parameter`). A read is an error.
    pub const NOT_YET: u16 = 128;
    /// A view: a binding that holds a part of a value in place, with no
    /// count of its own, and that nothing takes out of. A match guard's
    /// twin of its arm's binding is one (`flow.match.guard.borrow`).
    pub const VIEW: u16 = 256;
}

/// Sub-body flags (u8).
pub(crate) mod sub_flags {
    /// A generic local function's body (`fn.local.declare` with its own
    /// type parameters), checked once over them. Its defining `Closure`
    /// (record: capture start, capture count) makes no value. Each use is
    /// a `Closure` of the same sub whose record adds the index of the
    /// function's first own type parameter and its type arguments; that
    /// value's code is the body's instance at those arguments.
    pub(crate) const GENERIC: u8 = 1;
    /// The root result forwards an input loan. Callers that keep its bits
    /// state their own retain; this body returns no owned count.
    pub(crate) const BORROWED_RESULT: u8 = 4;
}

/// Ownership mode in a `Return`'s second word. `NONE` keeps the ordinary
/// owned result convention; only ownership planning writes this mode.
pub mod return_word {
    pub const BORROWED: u32 = 1;
}

/// How far a body is lowered: as the checker built it, built lowered, or
/// after its last lowering. Whether it is one instance's body is
/// [`Body::instance`], apart from this: a generic item's own body is
/// owned and elaborated too, and stays generic.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Phase {
    /// The checker's form, which the ownership passes take.
    #[default]
    Checked,
    /// A body built lowered, its counts already stated: a count shim
    /// (`pkg.layout.shims`). No ownership pass runs on it, so invariant 22
    /// does not apply, and a backend lowers each count statement as
    /// written, on a borrowed value too.
    Lowered,
    /// A body after its last lowering (`pkg.own.elaborate`): what a
    /// backend emits, checked by the lowered-TIR contract
    /// (`pkg.tir.owned.verify`).
    Elaborated,
}

impl Phase {
    /// The phase of wire byte `v`.
    #[must_use]
    pub(crate) fn from_u8(v: u8) -> Option<Self> {
        [Phase::Checked, Phase::Lowered, Phase::Elaborated]
            .get(usize::from(v))
            .copied()
    }
}

/// One reference-bearing fragment of a call's argument or result. Paths
/// stay relative to a value, so instance layout supplies physical slots.
/// Equal origins name possible loan sources within this call. An open
/// type parameter expands its fragment to the instance's reference slots.
///
/// A fragment names its argument by position (`Role::Arg`), as MIR's
/// region constraints name an operand, never by the value passed there:
/// a pass that substitutes an argument's value (a spill, a temporary, a
/// forwarded copy) keeps every row true, and only a pass that changes
/// the call itself keeps or removes its rows (invariant 16).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoanSlot {
    pub call: u32,
    /// The argument's position, or [`LoanSlot::RESULT`].
    pub arg: u32,
    pub path: Vec<LoanField>,
    pub origin: u32,
    pub expand: bool,
}

impl LoanSlot {
    /// The `arg` of a fragment of the call's result.
    pub const RESULT: u32 = NONE;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LoanField {
    Field(u32),
    Variant(u32),
}

/// Where a syntax node of a body stands, for a diagnostic: node `node` of
/// the parse of the module that holds the body's source. That is the
/// module of the body's item, but for a derive instance, whose body is
/// its template method's, checked at the opt-in
/// (`annot.template.instance`): its nodes are the template's, in the
/// module that declares the template (`annot.template.module`).
/// `NodeIdx::NONE` asks for the item's declaration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceAt {
    pub item: DefId,
    /// Whether the body is a derive instance: its nodes are its
    /// template method's.
    pub derived: bool,
    pub node: NodeIdx,
}

impl SourceAt {
    /// Instruction `i` of `b`, a body of `item`.
    #[must_use]
    pub fn of(item: DefId, b: &Body, i: usize) -> Self {
        Self {
            item,
            derived: b.kind == BodyKind::DeriveInstance,
            node: b.syn[i],
        }
    }

    /// The declaration of `item`.
    #[must_use]
    pub fn decl(item: DefId) -> Self {
        Self {
            item,
            derived: false,
            node: NodeIdx::NONE,
        }
    }
}

/// One body: the columns of §4.13.11 "Encoding".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Body {
    pub item: DefId,
    pub kind: BodyKind,
    /// How far the body is lowered ([`Phase`]).
    pub phase: Phase,
    /// One instance's body, whose types are concrete and whose trait
    /// calls are chosen (`docs/future-work/INSTANCE_TIR.md` at 421bcec83,
    /// "Phase mark"; invariant 24, `pkg.tir.owned.verify`), set before the
    /// ownership passes; otherwise the checker's generic form. A
    /// non-generic item's checked body becomes its one instance's by
    /// setting the mark, with no copy. Hashed, so an instance body's TIR
    /// hash differs from its checked body's.
    pub instance: bool,
    pub tags: Vec<Tag>,
    pub data: Vec<[u32; 2]>,
    pub ty: Vec<Ty>,
    pub syn: Vec<NodeIdx>,
    pub extra: Vec<u32>,
    pub local_ty: Vec<Ty>,
    pub local_name: Vec<Symbol>,
    pub local_syn: Vec<NodeIdx>,
    pub local_flags: Vec<u16>,
    pub sub_root: Vec<u32>,
    /// Parameter locals per sub-body: `start` points at a length prefix in
    /// `extra`, and `len` is the number of following local IDs. An empty
    /// range reaches no words, regardless of `start`. Read through
    /// [`Body::sub_param_locals`]; the root's ordinary parameters instead
    /// come from local flags, excluding the nested sub-bodies' parameters.
    pub sub_params: Vec<Range32>,
    pub sub_flags: Vec<u8>,
    pub label_inst: Vec<u32>,
    pub cap_local: Vec<LocalId>,
    pub cap_mode: Vec<CaptureMode>,
    /// The body's constants: type and bits (`Ref::konst(i)` is row i).
    /// A `string` constant's bits index `strings`.
    pub consts: Vec<(Ty, u64)>,
    /// The body's string literals, by `string` constant.
    pub strings: Vec<Box<str>>,
    /// What a `Fact` body's facts are attached to (`Point`, `Point.x`, a
    /// function's name), which a panic while it runs names
    /// (`annot.fact.eval.panic-runtime`); empty for any other kind.
    pub label: Box<str>,
    /// The overflow-checked operations whose integer type is a literal's
    /// `usize` default (`types.literal.local.default`): per row, the
    /// instruction and the local it reads plus one, or 0 when it reads
    /// none (`flow.panic.report.fallback`). Sorted by instruction. A
    /// location-like column, outside the hash: it changes no code.
    pub fallback: Vec<[u32; 2]>,
    /// The calls whose result a bare `&T` or `&mut T` binding stores: per
    /// row, the call and the argument whose reference the result holds
    /// (`ref.excl.call`), which the backend may register as a run-time
    /// loan (`ref.excl.alias.loan`). The checker's output, hashed.
    pub held_args: Vec<(u32, u32)>,
    /// Per-call origin groups and value-relative reference fragments,
    /// exported after generic argument/result dependencies are lined up.
    pub loan_slots: Vec<LoanSlot>,
    /// An init body's constant-initialized bindings
    /// (`module.init.constant`): per row, the binding, its scalar type
    /// and its value's bits, low word first. The backend gives the binding
    /// that value before any statement runs, so the body stores none of
    /// them. The checker's output, hashed.
    pub const_inits: Vec<(DefId, Ty, [u32; 2])>,
    /// An init body's constant-initialized bindings of a type made of
    /// several values (`module.init.constant`): per row, the binding, its
    /// type and its value's words in [`Body::const_words`]. The backend gives the binding that
    /// value when its module cycle's initialization starts, so the body
    /// stores none of them. The checker's output, hashed.
    pub const_values: Vec<(DefId, Ty, Range32)>,
    /// The words of [`Body::const_values`]: one tree a value, in prefix order,
    /// read against the binding's type:
    ///
    /// - 0, then the value's bits, low word first: an integer, a `bool` or
    ///   a `char`;
    /// - 1, then the count `n`, then `n` scalars' bits, two words each: a
    ///   `List` literal of constants, its values in static data;
    /// - 2, then the referent's tree: a `box` of a constant, an object in
    ///   static data that no count changes;
    /// - 3, then the count of fields, then each field's tree in declaration
    ///   order: a struct literal.
    pub const_words: Vec<u32>,
    /// The ownership passes' exit set (`docs/compiler/tir-v2.md`,
    /// "Ownership statements"): per row, a sub-body and an owned local of
    /// it that may still hold a value at the sub-body's one exit, which
    /// drops it. Sorted, each row once. A pass output: empty in the
    /// checker's TIR (invariant 22); the wire's owned section.
    pub exit_drops: Vec<(SubId, LocalId)>,
    /// Where each local lives (`own/storage.rs`): per row, a sub-body, a
    /// local and its storage there. A local with no row lives in Wasm
    /// locals. Sorted, each pair once. A pass output: empty in the
    /// checker's TIR (invariant 22); the wire's owned section.
    pub storage: Vec<(SubId, LocalId, Storage)>,
    /// Each suspension point's cancel block, as rustc's `Yield` names its
    /// `drop` target: per row, a point and a `Block` no list holds, which
    /// the point runs when cancelled there; known-null fills it. Sorted,
    /// one row per point. A pass output: empty in the checker's TIR
    /// (invariant 22); the wire's owned section.
    pub cancel: Vec<(u32, u32)>,
    /// Unary RC forwarding identities: (wrapper/construction, source Read).
    /// Sorted ownership-pass output. Single-hop scopes/coercions need no row;
    /// read modes remain authoritative for whether the identity is borrowed.
    pub forwarded_reads: Vec<(u32, u32)>,
    /// The calls a release build may lower as tail calls
    /// (`pkg.own.tail`): each a `Call` or `CallValue` whose value its
    /// sub-body returns with nothing run after it, none of whose arguments
    /// may point into the caller's frame, in a sub-body that never
    /// suspends. A backend lowers one only where its own exit adds
    /// nothing (`crates/hd_wasm/DESIGN.md` §23.42). Sorted, each once.
    /// A pass output of release builds: empty in the checker's TIR
    /// (invariant 22) and in every dev body; the wire's owned section.
    pub tail_calls: Vec<u32>,
    /// The exit chains (`pkg.own.elaborate`), rustc's `DropTree` for the
    /// exit set (`rustc_mir_build/src/builder/scope.rs`): per node, its
    /// sub-body, a `Block` no list holds that releases one member of the
    /// sub-body's exit set, and the node that runs next, an earlier node
    /// of the same sub-body, or `NONE` for the way out. Grouped by
    /// sub-body. A pass output: empty in the checker's TIR (invariant 22);
    /// the wire's owned section.
    pub exit_tree: Vec<[u32; 3]>,
    /// Each `Return` that leaves through an exit chain, and the node it
    /// enters ([`Body::exit_tree`]); one with no row has no exit set left
    /// to release. Sorted, each once. A pass output: empty in the
    /// checker's TIR (invariant 22); the wire's owned section.
    pub exits: Vec<(u32, u32)>,
    /// Per way out (a `Return`, or a sub-body's root `Block` for its end),
    /// each exit-set local ([`Body::exit_drops`]) that known-null finds
    /// empty there (`pkg.own.known`, rule 3), which it neither releases nor
    /// tests. Sorted. An ownership pass's note to `pkg.own.elaborate`, which
    /// empties it: empty in the checker's TIR (invariant 22) and in an
    /// elaborated body; the wire's owned section.
    pub exit_empty: Vec<(u32, LocalId)>,
    /// Per instruction of a body the ownership passes made, the checker's
    /// instruction it came from, which a call it writes names as its
    /// anchor in the line table (`crates/hd_wasm/DESIGN.md` §15.9),
    /// since the anchor is resolved against the `check` entry's body; `NONE`
    /// for an instruction the passes added. Empty in the checker's TIR,
    /// where each instruction is its own ([`Body::anchor`]). The driver
    /// fills it before the passes and every rebuild carries it; the
    /// wire's owned section.
    pub anchors: Vec<u32>,
    /// The inliner's provenance rows ([`Inlined`]); the wire's owned
    /// section.
    pub inlined: Inlined,
    /// What the owned body accesses and lends through counted pointers
    /// ([`Pointers`]); the wire's owned section.
    pub pointers: Pointers,
    /// What it does with the parameters it may take by address, in the
    /// emitter's words (`selfhost/src/emit/taken.hd`); the wire's owned
    /// section.
    pub taken: Vec<u32>,
}

/// What an instance's body accesses and lends through its `*T`s, which the
/// program's pointer loans are decided from. The ownership job writes it
/// (`selfhost/src/own/pointer/packed.hd`), and collection and the emitter
/// read it; here it only travels with its body. `words` names a type or a
/// definition by its row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pointers {
    pub words: Vec<u32>,
    pub types: Vec<Ty>,
    pub defs: Vec<DefId>,
}

/// Where a body's inlined copies came from (`crate::inline`): pass
/// output, empty in the checker's TIR.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Inlined {
    /// Borrowed parameters copied into this body: their local (NONE for
    /// direct substitution) and the exact caller argument. Counted copies
    /// do not inherit this provenance. A pending copy uses NONE as argument
    /// until its call binds it; emitted bodies contain only bound rows.
    pub borrowed: Vec<(LocalId, u32)>,
    /// The copies, each `[first, len, callee, call]`, sorted: an anchor
    /// `INLINED | a` with `first <= a < first + len` names instruction
    /// `a - first` of the callee's checker body, which the copy's call at
    /// anchor `call` ran ([`Body::inlined_frame`]); `call` is itself
    /// `INLINED | a` of an earlier row for a copy made inside a copy
    /// (release, bottom-up).
    pub frames: Vec<[u32; 4]>,
    /// Sparse source-instruction overrides for dense inlined anchors: the
    /// virtual anchor and its instruction in the frame's checked body.
    /// Sorted.
    pub origins: Vec<[u32; 2]>,
    /// Logical shared captures whose function values were eliminated by
    /// inlining: (creation sub-body, row in `cap_local`/`cap_mode`). Their
    /// cell alias/loan contract survives the environment while a live
    /// closure or a run-time loan may still observe the cell
    /// ([`crate::inline::settle_captures`]).
    pub shared: Vec<(SubId, u32)>,
    /// Copy-capture provenance after literal elimination: (creation
    /// sub-body, snapshot local, creator local). Only captures share
    /// creator own-loan context; ordinary reference copies remain distinct
    /// aliases. Snapshots are appended after their creators.
    pub captures: Vec<(SubId, LocalId, LocalId)>,
}

/// `Body::new` comes with the wire form from one column table
/// (`wire::columns!`).
impl Body {
    /// Whether instruction `i` is a `Coerce` that keeps its operand's
    /// values as they are (`Weaken`, `Variance`, `RowSubsume`,
    /// `SuspendFnToCtor`, `Identity`, `ProviderAsRef`): its value is its
    /// operand's, so it takes the operand's count, or none of a borrow.
    #[must_use]
    pub(crate) fn same_value_coercion(&self, i: usize) -> bool {
        self.tags.get(i) == Some(&Tag::Coerce)
            && self
                .extra
                .get(self.data[i][1] as usize + 1)
                .is_some_and(|&k| {
                    [
                        Coercion::Weaken,
                        Coercion::Variance,
                        Coercion::RowSubsume,
                        Coercion::SuspendFnToCtor,
                        Coercion::Identity,
                        Coercion::ProviderAsRef,
                    ]
                    .iter()
                    .any(|c| *c as u32 == k)
                })
    }

    /// Whether instruction `i` is an optional injection, a `Coerce` that
    /// wraps its operand in `.Some`.
    #[must_use]
    pub(crate) fn wraps_some(&self, i: usize) -> bool {
        self.tags.get(i) == Some(&Tag::Coerce)
            && self.extra.get(self.data[i][1] as usize + 1) == Some(&(Coercion::WrapSome as u32))
    }

    /// The explicit arguments of any call form, before its provider footer.
    /// Noncalls and empty argument records have no arguments.
    #[must_use]
    pub fn call_args(&self, i: usize) -> &[u32] {
        let Some(footer) = self.call_footer(i) else {
            return &[];
        };
        let start = self.data[i][1] as usize + 1;
        // call_footer validated the complete record and its three-word
        // footer, so this prefix is in bounds even for malformed headers.
        &self.extra[start..footer]
    }

    /// The provider footer of any call form; noncalls and empty records
    /// have none. Footer kinds and range words are metadata, not SSA values.
    #[must_use]
    pub(crate) fn call_providers(&self, i: usize) -> Providers {
        let Some(at) = self.call_footer(i) else {
            return Providers::None;
        };
        match self.extra.get(at..at + 3) {
            Some(&[1, start, len]) => Providers::Pairs(Range32 { start, len }),
            Some(&[2, value, _]) => Providers::Context(Ref(value)),
            _ => Providers::None,
        }
    }

    /// The absolute `extra` position of the provider kind word.
    pub(crate) fn call_footer(&self, i: usize) -> Option<usize> {
        if !matches!(
            self.tags.get(i)?,
            Tag::Call | Tag::Await | Tag::CallValue | Tag::AwaitValue | Tag::DefaultCall
        ) {
            return None;
        }
        let at = self.data.get(i)?[1] as usize;
        let len = *self.extra.get(at)? as usize;
        if len < 3 {
            return None;
        }
        let end = at.checked_add(1)?.checked_add(len)?;
        self.extra.get(at..end)?;
        Some(end - 3)
    }

    /// Whether instruction `i` coerces a value of a closure's own type to
    /// its signature's function value (`fn.closure.coerce`), which takes
    /// the value and its counts.
    #[must_use]
    pub(crate) fn closure_to_fn(&self, i: usize) -> bool {
        self.tags.get(i) == Some(&Tag::Coerce)
            && self.extra.get(self.data[i][1] as usize + 1) == Some(&(Coercion::ClosureToFn as u32))
    }

    /// Whether [`Body::closure_to_fn`] `i` makes its object in the maker's
    /// frame (`pkg.own.frame`, rule 8): its evidence word is
    /// [`CLOSURE_IN_FRAME`]. It lends the value, whose counts the object's
    /// image borrows, rather than taking them.
    #[must_use]
    pub(crate) fn closure_to_frame_fn(&self, i: usize) -> bool {
        self.closure_to_fn(i)
            && self.extra.get(self.data[i][1] as usize + 2) == Some(&CLOSURE_IN_FRAME)
    }

    /// The checked `(required key K, whole supplier H)` recipe of a row
    /// adapter. The list's type words are metadata, never value operands.
    #[must_use]
    pub(crate) fn row_adaptation(&self, i: usize) -> Option<TyList> {
        if self.tags.get(i) != Some(&Tag::Coerce) {
            return None;
        }
        let at = self.data.get(i)?[1] as usize;
        let record = self.extra.get(at..at.checked_add(3)?)?;
        (record[0] == 2 && record[1] == Coercion::RowAdapt as u32 && record[2] != NONE)
            .then_some(TyList(record[2]))
    }

    /// The callee of call `i`, a `Call` or `Await` ([`Tag::is_call`]).
    #[must_use]
    pub fn callee(&self, i: usize) -> Option<Callee> {
        Callee::from_words(self.record(self.data[i][0]))
    }

    /// A record in `extra`: its words after the length word; `NONE`
    /// reads as the empty record.
    #[must_use]
    pub fn record(&self, at: u32) -> &[u32] {
        if at == NONE {
            return &[];
        }
        let n = self.extra[at as usize] as usize;
        &self.extra[at as usize + 1..at as usize + 1 + n]
    }

    /// The parameter local whose ownership value `v` is (an
    /// `IntrinsicOp::ParamOwned`), if it is one.
    #[must_use]
    pub(crate) fn param_owned(&self, v: u32) -> Option<u32> {
        let i = Ref(v).as_inst()?.0 as usize;
        if self.tags.get(i) != Some(&Tag::Intrinsic)
            || IntrinsicOp::from_u32(self.data[i][0]) != Some(IntrinsicOp::ParamOwned)
        {
            return None;
        }
        let k = *self.record(self.data[i][1]).first()? & !Ref::CONST_BIT;
        u32::try_from(self.consts.get(k as usize)?.1).ok()
    }

    /// The parameter locals explicitly recorded for sub-body `sub`.
    /// Empty ranges do not dereference their offset, including a copied
    /// body's default root range. The range length is authoritative.
    #[must_use]
    pub fn sub_param_locals(&self, sub: usize) -> &[u32] {
        let r = self.sub_params[sub];
        if r.len == 0 {
            return &[];
        }
        let start = r.start as usize + 1;
        &self.extra[start..start + r.len as usize]
    }

    /// Whether sub-body `sub` is a generic local function's
    /// ([`sub_flags::GENERIC`]).
    #[must_use]
    pub fn sub_is_generic(&self, sub: usize) -> bool {
        self.sub_flags
            .get(sub)
            .is_some_and(|f| f & sub_flags::GENERIC != 0)
    }

    /// Whether `Closure` instruction `i` instantiates a generic local
    /// function: its record holds captures, the first parameter index and
    /// own arguments, optionally followed by sparse enclosing arguments
    /// ([`sub_flags::GENERIC`]).
    #[must_use]
    pub fn is_instantiation(&self, i: usize) -> bool {
        self.tags[i] == Tag::Closure && matches!(self.record(self.data[i][1]).len(), 4 | 5)
    }

    /// Each instruction's sub-body ([`Topology::sub`]).
    #[must_use]
    pub fn inst_subs(&self) -> Vec<u32> {
        Topology::new(self).sub
    }

    /// A `CellFlag` instruction's constant row and the place word it
    /// holds ([`IntrinsicOp::CellFlag`]); `None` for any other instruction.
    #[must_use]
    pub fn cell_flag_place(&self, i: usize) -> Option<(usize, u32)> {
        if self.tags[i] != Tag::Intrinsic
            || IntrinsicOp::from_u32(self.data[i][0]) != Some(IntrinsicOp::CellFlag)
        {
            return None;
        }
        let arg = Ref(*self.extra.get(self.data[i][1] as usize + 1)?);
        if arg.as_inst().is_some() {
            return None;
        }
        let c = (arg.0 & !Ref::CONST_BIT) as usize;
        Some((c, u32::try_from(self.consts.get(c)?.1).ok()?))
    }

    /// Decodes a place word ([`place`]); `None` when it is malformed: a
    /// record out of range, an unknown root kind, or a projection with
    /// stray payload bits or of the unused kind.
    #[must_use]
    pub fn decode_place(&self, word: u32) -> Option<Place> {
        use place::{
            BARE_LOCAL, PROJ_DEREF, PROJ_FIELD, PROJ_INDEX, PROJ_KIND, PROJ_VARIANT, ROOT_GLOBAL,
            ROOT_LOCAL, ROOT_PTR, ROOT_VALUE,
        };
        if word & BARE_LOCAL != 0 {
            return Some(Place::local(LocalId::from_raw(word & !BARE_LOCAL)));
        }
        let at = word as usize;
        let n = *self.extra.get(at)? as usize;
        let rec = self.extra.get(at + 1..at + 1 + n)?;
        let (root, mut rest) = match rec {
            [ROOT_LOCAL, l, rest @ ..] => (PlaceRoot::Local(LocalId::from_raw(*l)), rest),
            [ROOT_GLOBAL, d, t, rest @ ..] => {
                (PlaceRoot::Global(DefId::from_raw(*d), Ty(*t)), rest)
            }
            [ROOT_VALUE, v, rest @ ..] => (PlaceRoot::Value(Ref(*v)), rest),
            [ROOT_PTR, v, rest @ ..] => (PlaceRoot::Ptr(Ref(*v)), rest),
            _ => return None,
        };
        let mut proj = Vec::with_capacity(rest.len());
        while let [w, more @ ..] = rest {
            rest = more;
            proj.push(match (w & PROJ_KIND, w & PROJ_INDEX) {
                (PROJ_FIELD, k) => Proj::Field(k),
                (PROJ_DEREF, 0) => Proj::Deref,
                (PROJ_VARIANT, k) => Proj::Variant(k),
                _ => return None,
            });
        }
        Some(Place { root, proj })
    }

    /// The type of value word `word`: an instruction's or a constant's.
    /// `None` when the word names no row.
    #[must_use]
    pub fn value_ty(&self, word: u32) -> Option<Ty> {
        match Ref(word).as_inst() {
            Some(i) => self.ty.get(i.0 as usize).copied(),
            None => self
                .consts
                .get((word & !Ref::CONST_BIT) as usize)
                .map(|c| c.0),
        }
    }

    /// The top-level binding a plain global read `i` reads: a `Read` of
    /// a global root with no projection, `[@g]`. `None` for any other
    /// instruction.
    #[must_use]
    pub fn global_read(&self, i: usize) -> Option<DefId> {
        let p = (self.tags[i] == Tag::Read).then(|| self.view(self.data[i][0]))?;
        match p.root {
            Root::Global(d, _) if p.whole() => Some(d),
            _ => None,
        }
    }

    /// What stands for a body of `item` that has an error, reported at `node`:
    /// one poison value.
    #[must_use]
    pub fn poison(item: DefId, kind: BodyKind, node: NodeIdx) -> Self {
        let mut body = Body::new(item, kind);
        body.tags = vec![Tag::Poison, Tag::Block];
        body.data = vec![[NONE, NONE], [0, 0]];
        body.ty = vec![Ty::POISON; 2];
        body.syn = vec![node; 2];
        // The block's one member.
        body.extra = vec![1, 0];
        body.sub_root.push(1);
        body.sub_params.push(Range32::default());
        body.sub_flags.push(0);
        body
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.tags.len()
    }
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.tags.is_empty()
    }
}

/// What a type word in a record holds ([`record_type_words`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypeWord {
    Ty,
    List,
}

/// Calls `f` with each `extra` position that holds a type or a type list,
/// each once: the records [`map_body_types`] maps (callees, `ItemRef`,
/// `DefaultCall`, instantiated closures, `ProviderGet`, `With` and
/// `ContextNew`, `RowAdapt` evidence, provider keys and global place
/// roots). One pass over the instructions, plus a sort of the provider
/// keys and place roots that instructions may share.
pub fn record_type_words(b: &Body, f: &mut dyn FnMut(usize, TypeWord)) {
    for i in 0..b.tags.len() {
        inst_record_type_words(b, i, f);
    }
    let mut keys = Vec::new();
    for i in 0..b.len() {
        if let Providers::Pairs(r) = b.call_providers(i) {
            keys.extend((0..r.len).step_by(2).map(|k| (r.start + k) as usize));
        }
    }
    keys.sort_stable();
    keys.dedup();
    for at in keys {
        f(at, TypeWord::Ty);
    }
    // A global root's type; instructions may share a place record, which
    // is visited once.
    for at in global_place_types(b) {
        f(at, TypeWord::Ty);
    }
}

/// The type words of instruction `i`'s own records ([`record_type_words`]),
/// without its call's provider keys or a global place root's type.
pub(crate) fn inst_record_type_words(b: &Body, i: usize, f: &mut dyn FnMut(usize, TypeWord)) {
    let [a, w] = b.data[i];
    match b.tags[i] {
        Tag::Call | Tag::Await => {
            // `[0, def, targs]` or `[1, trait, method, self_ty, targs,
            // kind, value]` (`Callee::words`).
            let at = a as usize + 1;
            match b.extra.get(at).copied() {
                Some(0) => f(at + 2, TypeWord::List),
                Some(1) => {
                    f(at + 3, TypeWord::Ty);
                    f(at + 4, TypeWord::List);
                }
                _ => {}
            }
        }
        Tag::Coerce if b.row_adaptation(i).is_some() => f(w as usize + 2, TypeWord::List),
        Tag::ProviderGet => f(a as usize + 1, TypeWord::Ty),
        Tag::With | Tag::ContextNew => {
            let len = b.extra[a as usize] as usize;
            for k in 0..len / 2 {
                f(a as usize + 1 + 2 * k, TypeWord::Ty);
            }
        }
        Tag::ItemRef => f(w as usize + 1, TypeWord::List),

        Tag::DefaultCall => f(a as usize + 2, TypeWord::List),
        Tag::Closure if b.is_instantiation(i) => {
            f(w as usize + 4, TypeWord::List);
            if b.record(w).len() == 5 {
                f(w as usize + 5, TypeWord::List);
            }
        }
        _ => {}
    }
}

/// The `extra` positions of the type words of global place roots, each
/// once, though instructions share a record ([`place`]).
#[must_use]
pub(crate) fn global_place_types(b: &Body) -> Vec<usize> {
    let mut out: Vec<usize> = (0..b.len())
        .flat_map(|i| {
            let (oa, ob) = b.tags[i].operands();
            [(b.data[i][0], oa), (b.data[i][1], ob)]
        })
        .filter(|&(word, op)| {
            op == Op::Place
                && word & place::BARE_LOCAL == 0
                && b.extra.get(word as usize + 1) == Some(&place::ROOT_GLOBAL)
        })
        .map(|(word, _)| word as usize + 3)
        .collect();
    out.sort_stable();
    out.dedup();
    out
}

/// An instruction number or column length as the `u32` the columns hold.
/// Converts a checked TIR column or record position to its encoded index.
#[must_use]
pub fn u32_of(i: usize) -> u32 {
    u32::try_from(i).expect("insts")
}

#[cfg(test)]
mod tests {
    use super::{BodyKind, Tag, TirBuilder};
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_types::Ty;

    /// Places of every root and projection kind, from the design's
    /// examples (`docs/compiler/tir-v2.md`, "Places").
    fn places() -> Vec<super::Place> {
        [
            "[$3]",
            "[*$0 .0]",
            "[$1 .2 .0]",
            "[*$0 .2 .3]",
            "[*%3 .0]",
            "[*$4 .1]",
            "[$0 as .1 .0]",
            "[@7:9 .1]",
            "[%c2 * .1]",
            "[**$2 .0 * .1]",
        ]
        .iter()
        .map(|t| t.parse().expect(t))
        .collect()
    }

    #[test]
    fn places_round_trip_through_words_and_text() {
        use super::{Place, PlaceRoot, Proj, place};
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        for p in places() {
            let word = b.place(&p);
            assert_eq!(b.body_mut().decode_place(word).as_ref(), Some(&p), "{p}");
            assert_eq!(p.to_string().parse::<Place>().as_ref(), Ok(&p));
            let bare = matches!(p.root, PlaceRoot::Local(_)) && p.proj.is_empty();
            assert_eq!(word & place::BARE_LOCAL != 0, bare, "{p}");
        }
        // `self.x` through `self: &mut Point`: `[4, 0, 0, 1<<30, 0]`.
        let p: Place = "[*$0 .0]".parse().expect("place");
        let word = b.place(&p);
        let body = b.body_mut();
        assert_eq!(body.extra[word as usize..], [4, 0, 0, 1 << 30, 0]);
        assert_eq!(p.proj, [Proj::Deref, Proj::Field(0)]);
        // Leading dereferences print before the root, later ones after.
        let p: Place = "[**$2 .0 * .1]".parse().expect("place");
        assert_eq!(p.proj[..3], [Proj::Deref, Proj::Deref, Proj::Field(0)]);
        assert_eq!(p.to_string(), "[**$2 .0 * .1]");
        // A pointer's target: `[2, 4, %3]`.
        let p: Place = "[ptr %3]".parse().expect("place");
        let word = b.place(&p);
        assert_eq!(b.body_mut().extra[word as usize..], [2, 4, 3]);
        assert_eq!(p.to_string(), "[ptr %3]");
        for bad in [
            "$0", "[]", "[$x]", "[$0 .]", "[$0 as]", "[$0 [5]]", "[#1]", "[ptr $0]",
        ] {
            assert!(bad.parse::<Place>().is_err(), "{bad}");
        }
    }

    #[test]
    fn malformed_place_records_do_not_decode() {
        use super::place::PROJ_DEREF;
        let mut body = super::Body::new(DefId::from_raw(1), BodyKind::Fn);
        for (k, rec) in [
            vec![2, 5, 0],                 // root kind 5
            vec![3, 0, 0, PROJ_DEREF | 1], // a dereference with a payload
            vec![3, 0, 0, 2 << 30],        // the unused projection kind
            vec![1, 0],                    // a global root missing its type
            vec![9, 0, 0],                 // past the end of `extra`
        ]
        .into_iter()
        .enumerate()
        {
            let at = u32::try_from(body.extra.len()).expect("extra");
            body.extra.extend(&rec);
            assert_eq!(body.decode_place(at), None, "record {k}");
        }
    }

    /// Stage 1's forms (`docs/compiler/tir-v2.md`): `Point.shift`'s
    /// `self.x += dx`, whose read and store share one place record, then
    /// `p = 1; r := &mut p; *r = 5`. Types 40 to 42 stand in for `Point`,
    /// `&mut Point` and `&mut i32`.
    fn place_sample() -> super::Body {
        use super::{Place, PlaceRoot, PrimOp, Proj, ReadMode, local_flags::PARAM};
        let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
        let n = NodeIdx::from_raw(1);
        let blk = b.open_block();
        let _this = b.local(Ty(41), Symbol::from_raw(0), PARAM, n);
        let dx = b.local(Ty::I32, Symbol::from_raw(1), PARAM, n);
        let p = b.local(Ty::I32, Symbol::from_raw(2), 0, n);
        let r = b.local(Ty(42), Symbol::from_raw(3), 0, n);
        let x = b.place(&"[*$0 .0]".parse().expect("place"));
        let read = b.emit(Tag::Read, x, ReadMode::Use as u32, Ty::I32, n);
        let d = b.get(dx, crate::ir::ReadMode::Copy, Ty::I32, n);
        let sum = b.prim(PrimOp::Add as u32, &[read, d], Ty::I32, n);
        b.emit(Tag::Store, x, sum.0, Ty::VOID, n);
        let one = b.const_value(Ty::I32, 1);
        let at_p = b.place(&Place::local(p));
        b.emit(Tag::Store, at_p, one.0, Ty::VOID, n);
        let rf = b.emit(Tag::Ref, at_p, 1, Ty(42), n);
        let at_r = b.place(&Place::local(r));
        b.emit(Tag::Store, at_r, rf.0, Ty::VOID, n);
        let rv = b.get(r, crate::ir::ReadMode::Copy, Ty(42), n);
        let five = b.const_value(Ty::I32, 5);
        let through = b.place(&Place {
            root: PlaceRoot::Value(rv),
            proj: vec![Proj::Deref],
        });
        b.emit(Tag::Store, through, five.0, Ty::VOID, n);
        let root = b.close_block(blk, None, Ty::VOID, n);
        b.finish(root)
    }

    /// A top-level binding is read with `Read [@g]`: a place record with a
    /// global root and its type.
    #[test]
    fn global_reads_are_reads_of_a_global_root() {
        let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
        let n = NodeIdx::from_raw(1);
        let blk = b.open_block();
        let g = b.read_global(DefId::from_raw(9), crate::ir::ReadMode::Copy, Ty::I32, n);
        let root = b.close_block(blk, Some(g), Ty::I32, n);
        let body = b.finish(root);
        assert_eq!(body.global_read(0), Some(DefId::from_raw(9)));
        assert_eq!(
            body.decode_place(body.data[0][0])
                .expect("place")
                .to_string(),
            format!("[@9:{}]", Ty::I32.0)
        );
    }

    #[test]
    fn place_tags_name_their_values() {
        let b = place_sample();
        let shown: Vec<String> = (0..b.len())
            .filter(|&i| matches!(b.tags[i], Tag::Read | Tag::Store | Tag::Ref))
            .map(|i| {
                let [a, w] = b.data[i];
                let p = b.decode_place(a).expect("place");
                format!(
                    "{} {p} {:?}",
                    b.tags[i].name(),
                    super::slot_words(&b, i, |s| matches!(s, super::Word::Value(_)))
                ) + &if b.tags[i] == Tag::Store {
                    String::new()
                } else {
                    format!(" {w}")
                }
            })
            .collect();
        let c = |k: u32| super::Ref::konst(k).0;
        assert_eq!(
            shown,
            [
                "Read [*$0 .0] [] 0".to_owned(),
                "Read [$1] [] 1".to_owned(),
                "Store [*$0 .0] [2]".to_owned(),
                format!("Store [$2] [{}]", c(0)),
                "Ref [$2] [] 1".to_owned(),
                "Store [$3] [5]".to_owned(),
                "Read [$3] [] 1".to_owned(),
                format!("Store [*%7] [7, {}]", c(1)),
            ]
        );
        assert_eq!(b.global_read(1), None);
        // The read and the store of `self.x` share one record.
        let x = |t: Tag| b.tags.iter().position(|x| *x == t).map(|i| b.data[i][0]);
        assert_eq!(x(Tag::Read), x(Tag::Store));
    }
}
