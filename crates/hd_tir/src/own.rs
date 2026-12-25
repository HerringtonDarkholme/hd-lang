//! What the Rust compiler still reads of an owned body: the facts the
//! passes are asked ([`OwnCx`]), the write effects and argument promotions
//! the inliner decides from, the count and loan statements the backend
//! lowers, and the whole-program loan analysis at link time ([`pointer`]).
//!
//! The ownership passes themselves are hd: `selfhost/src/own/run.hd` runs
//! them over one body in the optimizer stage, and
//! `selfhost/src/tir/owned/verify.hd` verifies their output.

use hd_types::Ty;

use crate::ir::{Body, Callee, Coercion, NONE, Ref, Root, Tag, u32_of};

pub mod full_copy;

pub mod loans;

pub mod pointer;
pub mod promote;
mod reason;
pub(crate) mod splice;
pub use splice::{BatchInsert, compact_labels, insert_batch, reorder};
mod storage;
pub use storage::RecursiveBindings;
pub use storage::captures as closure_captures;
pub use storage::settle;

pub use reason::Reason;

/// Whether a value of a type may be copied ([`OwnCx::copies`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tri {
    No,
    Yes,
    /// It holds a type parameter without a `Copy` bound, which an instance
    /// decides: only a generic item's own body holds one.
    Maybe,
}

/// How a call passes one argument, by the callee's signature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pass {
    /// A value parameter: the callee owns the argument's count, so the
    /// call consumes it. A type parameter's (or an associated type's)
    /// value parameter is one too: an instance that makes it a value owns
    /// the argument, and one that makes it a reference borrows it, after
    /// which the backend releases what the call consumed.
    Owned,
    /// A reference parameter, a suspending callee's argument (its cold
    /// constructor counts what it keeps), or an `@intrinsic` callee's
    /// argument (the backend lowers the call in place and counts what it
    /// keeps), unless the intrinsic takes over its value argument, as
    /// `string_from_bytes` does: the caller keeps its value.
    Lent,
}

/// A concrete parameter's count convention, recorded by the TIR context.
/// An uncounted value differs from a lent reference: the latter also lends
/// its reads, even though neither convention emits a count operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParameterMode {
    Uncounted,
    Owned,
    Lent,
}

/// One function-value input convention, shared by ownership and emission.
/// Native value transfer is independent of count ownership: a non-Copy
/// input can transfer its owner while lending its thin reference counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FunctionInput {
    pub mode: ParameterMode,
    /// The native owner and other counts transfer. Thin reference
    /// counts stay with the caller for representation-preserving variance.
    pub transfer: bool,
    /// The input holds a thin reference, as the ownership passes lay it
    /// out (`hd_layout::holds_thin_ref` while they run, when a closure is
    /// still its function value). Emission splits the input's counts by
    /// this record, not by the layout it sees later, where a closure is
    /// its captures, so a caller and an adapter agree on what each holds
    /// (#3116).
    pub thin: bool,
}

impl ParameterMode {
    /// Read the release summary's existing 64-slot lending mask.
    #[must_use]
    pub fn with_lends(self, lends: u64, parameter: usize) -> Self {
        if self == Self::Owned && lends & (1 << parameter) != 0 {
            Self::Lent
        } else {
            self
        }
    }
    #[must_use]
    pub fn pass(self) -> Pass {
        if self == Self::Owned {
            Pass::Owned
        } else {
            Pass::Lent
        }
    }
}

/// The facts the passes read besides the body (`docs/compiler/tir-v2.md`,
/// "What the passes read"): layout and signature facts, never another
/// body's.
pub trait OwnCx {
    /// The count convention of one concrete declaration/function-value input.
    fn parameter_mode(&self, _ty: Ty, _function: bool) -> ParameterMode {
        ParameterMode::Owned
    }

    /// Whether `ty` holds an inline `Drop` value; open types may be unknown.
    fn holds_drop(&self, _ty: Ty) -> Tri {
        Tri::Maybe
    }
    /// Whether a value of `ty` lives by address in an instance (#2031,
    /// `hd_layout::by_address`). Its slot is not zeroed, so a local of it
    /// that counts or holds a hook keeps a drop flag on its whole path
    /// (`drop_flags.rs`). It answers for the backend's layout: `Maybe`
    /// where that may differ, an open type or one holding a closure the
    /// link widens to its captures (#2535). The default answers no.
    fn by_address(&self, _ty: Ty) -> Tri {
        Tri::No
    }
    /// Whether dispatch may load a temporary trait value through a thin
    /// receiver reference. An open receiver may need the count in an instance.
    fn dynamic_receiver_may_load(&self, _callee: &Callee, _receiver: Ty) -> bool {
        false
    }

    /// Whether a call's ABI may construct a temporary row context: a
    /// direct target's row parameters, or a dynamic slot's requirement
    /// row. This reads the selected signature, not a body or its loans.
    fn call_has_requirement_context(&self, _callee: &Callee) -> bool {
        false
    }
    /// Whether the body's ABI has requirement keys or its own row parameters.
    /// An input without a signature infers these keys from its checked declaration.
    fn has_requirement_row(&self, _item: hd_base::DefId) -> bool {
        false
    }
    /// A direct call forwards this argument as its borrowed result.
    fn returned_loan(&self, _callee: &Callee) -> Option<u8> {
        None
    }
    /// Whether this call returns borrowed bits for a counted result.
    /// Its own retain is stated separately after the call.
    fn retains_result(&self, _callee: &Callee) -> bool {
        false
    }
    /// The argument whose storage this call's counted result shares: a
    /// returned loan, or a view of the argument's block that the callee
    /// takes no count for (the intrinsic table's `view`). Its retain is
    /// stated after the call ([`Self::retains_result`]). A view may be the
    /// empty value, which holds no block, so unlike a returned loan it
    /// never takes over the argument's own count.
    fn shared_argument(&self, callee: &Callee) -> Option<u8> {
        self.returned_loan(callee)
    }
    /// Whether this compiler-known call only reads storage: no allocation,
    /// callbacks or writes. Unknown source calls are conservative.
    fn call_reads_storage_only(&self, _callee: &Callee) -> bool {
        false
    }

    /// Whether a value of `ty` holds a counted leaf. The passes run over
    /// instances, whose types are concrete, and over a generic item's own
    /// body past the instance limit, where a type parameter's value counts.
    fn counted(&self, ty: Ty) -> bool;
    /// A reference's target type. None for a value that is not a reference.
    fn reference_target(&self, _ty: Ty) -> Option<Ty> {
        None
    }
    /// Whether converting the full source `from` to `to` reads an already
    /// erased referent's data owner, rather than keeping the source address
    /// or making a fresh box. Collection and ownership use the same decision.
    fn trait_value_widens(&self, _from: Ty, _to: Ty) -> bool {
        false
    }
    /// Whether every count `ty` holds is a local reference's, thin or a
    /// `&dyn`, which counts nothing (`selfhost/src/own/loan_ends.hd`). The default answers no.
    fn plain_reference(&self, _ty: Ty) -> bool {
        false
    }
    /// Whether the backend tracks a value of `ty` (`hd_layout::walk`): one
    /// with a counted reference, a thin local reference among them.
    fn tracked(&self, ty: Ty) -> bool {
        self.counted(ty)
    }
    /// A reference's target type, and whether it is a trait value (a fat
    /// reference).
    fn reference(&self, ty: Ty) -> Option<(Ty, bool)> {
        self.reference_target(ty).map(|t| (t, self.trait_value(t)))
    }
    /// Whether a call of `callee` adds its two integer arguments and
    /// wraps in every build (`int_wrapping_add`, `types.arith.always`).
    fn wrapping_add(&self, _callee: &Callee) -> bool {
        false
    }
    /// Whether `callee` is a pointer's `as_ref` (`ptr_ref`).
    fn pointer_ref(&self, _callee: &Callee) -> bool {
        false
    }
    /// Whether `callee`'s reference result is a plain address, made from
    /// the one raw address argument [`OwnCx::raw_addresses`] marks: an
    /// intrinsic whose declared shapes say so (`Ptr.as_ref`, `Ptr.as_mut`,
    /// `hd_iface::intrinsics::address_reference`), never a name. The
    /// default answers no.
    fn plain_result(&self, _callee: &Callee) -> bool {
        false
    }
    /// The arguments of a call of `callee`, by bit, that hold a raw address
    /// the call reads or writes memory through, or makes a reference from
    /// (`load_u32`, both of `copy`'s, `Ptr.as_ref`): the intrinsic table's
    /// `addresses`. Such an access is an access of what owns that memory
    /// (`frame::addresses`). The default answers none.
    fn raw_addresses(&self, _callee: &Callee) -> u32 {
        0
    }
    /// How argument `k` of `n` of a `Call` or `Await` of `callee` is
    /// passed. `Lent` whenever it is not `Owned`: a lent argument the
    /// callee's instance owns takes a count at the call, and an owned one
    /// an instance borrows is released after it (`layout::Pass` in the
    /// backend).
    fn pass(&self, callee: &Callee, k: usize, n: usize) -> Pass;
    /// Whether a direct suspending argument uses the owned cold ABI.
    fn cold_argument_transfers(&self, _: &Callee, _: usize, _: usize) -> bool {
        false
    }

    /// Whether an aligned ordinary source call's parameter may receive an
    /// owned count. This reads its selected signature, independently of
    /// `pass`'s logical summary. The concrete ABI's lends mask may still
    /// lend it; cold, intrinsic and unresolved dynamic calls are separate.
    fn call_argument_may_own(&self, _callee: &Callee, _k: usize, _n: usize) -> bool {
        false
    }
    /// [`OwnCx::pass`] for a `CallValue` of a value of function type
    /// `fn_ty`.
    fn pass_value(&self, fn_ty: Ty, k: usize, n: usize) -> Pass;
    /// Count ownership lent by a function-value argument independently of
    /// moving its noncopy components. Generic inputs may choose this
    /// conservatively; concrete lowering applies the actual count mask.
    fn function_lends_counts(&self, _fn_ty: Ty, _k: usize, _n: usize) -> bool {
        false
    }

    /// Whether a `Call` of `callee` may keep its argument `k` of `n` past
    /// the call: stored, captured or returned by the callee. Not
    /// [`OwnCx::pass`]: a suspending or intrinsic callee is passed its
    /// arguments `Lent` and may keep them. The default answers yes.
    fn keeps(&self, _callee: &Callee, _k: usize, _n: usize) -> bool {
        true
    }
    /// Whether `callee` may store origins from argument `from` through
    /// mutable argument `into`. Unlike `keeps`, this includes references
    /// derived from an argument the call itself lends. Unknown relations
    /// conservatively answer yes.
    fn stores_arg(&self, _callee: &Callee, _into: usize, _from: usize) -> bool {
        true
    }
    /// Whether a call of `callee` may reach memory outside its arguments:
    /// false only for the few std functions known pure. The borrow pass
    /// reads it.
    fn may_write(&self, callee: &Callee) -> bool;
    /// A complete effect summary. The default preserves the existing unknown
    /// call policy; a parameter-only answer must account for every write.
    fn call_writes(&self, callee: &Callee) -> Writes {
        Writes::whether(self.may_write(callee))
    }

    /// The first fields of the referent of `callee`'s reference parameter
    /// `k` that it or its callees may touch, sorted, into `out`: true when
    /// a release summary names them, false
    /// for any part.
    fn param_fields(&self, _callee: &Callee, _k: usize, _out: &mut Vec<u32>) -> bool {
        false
    }
    /// Whether parameter `k` of `n` of `item` is declared `&T` or `&mut T`,
    /// no counted reference: the reads behind it that exclusive mode may
    /// borrow across a call ([`crate::ir::sub_flags::EXCLUSIVE`]).
    fn local_ref_param(&self, _item: hd_base::DefId, _k: usize, _n: usize) -> bool {
        false
    }
    /// Whether `ty` is a trait value (`dyn T`, `mut dyn T`): the words of
    /// the counted pointer it is read through, its object held by that
    /// pointer's count. The default answers no.
    fn trait_value(&self, _ty: Ty) -> bool {
        false
    }
    /// The parts of a value of `ty` that is laid out in place in every
    /// instance, into `out`: the field types of a struct, a tuple or a
    /// newtype (`variant` `None`), or of variant `variant` of an enum that
    /// does not contain itself. False for any other type: a scalar, a
    /// string, a collection, a reference, a data type, a recursive enum,
    /// and a type that names a type parameter or an associated type, whose
    /// concrete layout is unavailable to this query. The move pass
    /// splits a base's `Drop` into its other parts' only when this holds.
    fn parts(&self, ty: Ty, variant: Option<u32>, out: &mut Vec<Ty>) -> bool;
    /// How the body of `item` receives its own parameter `k` of `n`:
    /// `Lent` when its caller keeps the argument alive for the call, so the
    /// body need not own it ([`OwnCx::pass`]'s `Lent`, for a function that
    /// does not suspend); `Owned` for a value parameter (a type
    /// parameter's too), for every parameter of a suspending function,
    /// whose frame holds a count of each, and for a body that is no
    /// function's. The borrow pass leaves a lent parameter the body never
    /// stores unowned, and an owned one too when no read of it keeps its
    /// value and the body does not suspend ([`OwnCx::suspending`]).
    fn received(&self, item: hd_base::DefId, k: usize, n: usize) -> Pass;
    /// Whether the body of `item` suspends, so that its frame holds a
    /// count of every parameter. The default answers yes, which leaves
    /// every owned parameter owned.
    fn suspending(&self, _item: hd_base::DefId) -> bool {
        true
    }
    /// Whether `item` is a root of the entry that only the entry calls:
    /// `main`, or a test case. Such a root with no suspension point runs
    /// as a plain function, on its first poll.
    fn entry_root(&self, _item: hd_base::DefId) -> bool {
        false
    }
    /// Whether a value of `ty` may hold a list or a map in place, which a
    /// count of it copies: a list, a map, a struct holding one in a field
    /// at any depth, or a type the instance decides. Hoisting reads it.
    fn holds_coll(&self, ty: Ty) -> bool;
    /// Whether a value of `ty` may hold a local reference: a reference of
    /// either kind, a trait value, or a type built of one. A type parameter
    /// never points into a local of its body (`ref.generic.body`). Frame locals' origins follow such
    /// values (`frame`). The default answers yes.
    fn holds_ref(&self, _ty: Ty) -> bool {
        true
    }
    /// Whether a value of `ty` may hold a suspension, `Suspend[R]`, or is
    /// one: it holds every reference its call's arguments held
    /// (`ref.dep.suspension`), though its type shows none. Frame locals'
    /// origins follow such values as they follow [`OwnCx::holds_ref`]'s
    /// (`frame`). The default answers no: a context with no `Suspend` type.
    fn holds_suspension(&self, _ty: Ty) -> bool {
        false
    }
    /// Whether a value of `ty` may hold a local reference, which can carry
    /// a loan: [`OwnCx::holds_ref`] but for a counted reference and a
    /// function value, which never captures a local reference
    /// (`ref.local.escape.fn-capture`). The default answers as `holds_ref`
    /// with counted references taken out.
    fn holds_local_ref(&self, ty: Ty) -> bool {
        self.holds_ref(ty) && !self.counted_refs_only(ty)
    }
    /// Whether a same-value coercion from `from` to `to` lends a counted
    /// reference as a local one (`ref.convert.lend`): the result points
    /// where the counted one does and holds none of its count, so the
    /// coercion consumes nothing, and what it lends from lives until the
    /// result's last use (`frame`, rule 5). The default answers no.
    fn lends(&self, _from: Ty, _to: Ty) -> bool {
        false
    }
    /// Whether every reference a value of `ty` may hold is counted (a
    /// `*T`), and it holds one: a copy of it keeps its own count of what
    /// it points into, and the borrow pass lends one only from a place
    /// that outlives the loan. Roots (`frame`, rule 5) follow no such
    /// value. The default answers no.
    fn counted_refs_only(&self, _ty: Ty) -> bool {
        false
    }
    /// Whether a value of `ty` may be copied (`ref.copy.structure`): `No`
    /// when it holds a type declared `!Copy` by value, `Maybe` when it
    /// holds a type parameter without a `Copy` bound, which an instance decides.
    /// A `&mut` counts as copied here: a copy of one is a reborrow, which
    /// takes no count. The copy verifier ([`uncopied`]) reads it. The
    /// default answers yes.
    fn copies(&self, _ty: Ty) -> Tri {
        Tri::Yes
    }
    /// Whether the optimized pipeline's release summaries read the body's
    /// result (`crates/hd_opt/DESIGN.md` §9): an owned parameter
    /// whose only kept reads go to binding locals is then left unowned too,
    /// so that callers may lend it.
    fn summarizes(&self) -> bool {
        false
    }
    /// The run's tables, by which a recording names its ids
    /// ([`crate::replay`]); `None` records nothing.
    fn names(&self) -> Option<crate::replay::Names<'_>> {
        None
    }
    /// The type pool, for the verifier's instance check (invariant 24);
    /// `None` skips it.
    fn pool(&self) -> Option<&hd_types::InternPool> {
        None
    }
    /// How a diagnostic spells `ty`.
    fn shown(&self, ty: Ty) -> String {
        format!("{ty:?}")
    }
}

pub mod return_loan;

/// Memory a call may change: anything outside it, or what the argument at a
/// bit's place refers to. `handles` are writes that only a proved generated
/// handle in that argument rules out. The stage solves them
/// (`pkg.own.memory_effects`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Writes {
    pub external: bool,
    pub parameters: u64,
    pub handles: u64,
}

impl Writes {
    pub const EXTERNAL: Self = Self {
        external: true,
        parameters: 0,
        handles: 0,
    };

    /// A call of which it is only known whether it writes.
    #[must_use]
    pub fn whether(writes: bool) -> Self {
        Self {
            external: writes,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn any(self) -> bool {
        self.external || self.parameters != 0 || self.handles != 0
    }
}

pub use crate::ir::{Loc, Operand, Role, operands};

/// The uses of each value in compressed rows, into reused buffers: value
/// `v`'s are `rows[at[v]..at[v + 1]]`, in instruction order, each its user
/// and what `keep` makes of the operand there (`None` leaves the operand
/// out; it must answer the same twice). Each pass keeps its own filter.
/// Two scans of the operands: O(instructions + operands).
pub(crate) fn use_rows<T: Copy>(
    b: &Body,
    ops: &mut Vec<Operand>,
    mut keep: impl FnMut(usize, &Operand) -> Option<T>,
    blank: T,
    (at, rows): (&mut Vec<u32>, &mut Vec<(u32, T)>),
) {
    let n = b.len();
    // Counted one slot up, so the fill below leaves each row's start.
    fill(at, n + 2, 0);
    for i in 0..n {
        operands(b, i, ops);
        for op in ops.iter().filter(|op| keep(i, op).is_some()) {
            at[op.value as usize + 2] += 1;
        }
    }
    for v in 0..n {
        at[v + 2] += at[v + 1];
    }
    fill(rows, at[n + 1] as usize, (NONE, blank));
    for i in 0..n {
        operands(b, i, ops);
        for op in ops.iter() {
            if let Some(x) = keep(i, op) {
                let k = &mut at[op.value as usize + 1];
                rows[*k as usize] = (u32_of(i), x);
                *k += 1;
            }
        }
    }
    at.truncate(n + 1);
}

/// The block owners whose value takes their block's tail: the arms of an
/// `If`, a `Match` and a switch (a switch outside a decision tree has a
/// value, as a generated body's do), a cleanup scope's and a `With`'s
/// body, a `RefDyn`'s address form, the right block of `And` and `Or`,
/// and a `Guard`'s condition. A loop's body, a match's decision block, a
/// `Guard`'s arms and a cleanup scope's suites end in no value anyone
/// reads.
pub(crate) fn owner_takes_tail(b: &Body, owner: u32, blk: u32) -> bool {
    let Some(&tag) = b.tags.get(owner as usize) else {
        return false;
    };
    let [a, w] = b.data[owner as usize];
    match tag {
        Tag::If
        | Tag::With
        | Tag::RefDyn
        | Tag::And
        | Tag::Or
        | Tag::SwitchTag
        | Tag::SwitchInt => true,
        Tag::Match => b.record(w).first() != Some(&blk),
        Tag::Scope => a == blk,
        Tag::Guard => a == blk,
        _ => false,
    }
}

/// Clears `v` and refills it with `n` copies of `x`, as a pass resets one
/// of its tables.
pub(crate) fn fill<T: Clone>(v: &mut Vec<T>, n: usize, x: T) {
    v.clear();
    v.resize(n, x);
}

/// The `RefDyn` of a `&dyn`, a local reference, whose trait value
/// coercion `i` makes, widening one (`Supertrait`) or converting a local
/// reference (`RefToTraitValue`): `i` is the tail of the `RefDyn`'s block,
/// which the checker closes right after it (`hd_check`'s `dynref.rs`), with
/// a few statements at most between. A `&dyn` counts nothing
/// (`ref.count.local`), so `i` lends its operand, which lives until the
/// `&dyn`'s last use (`frame`, rule 5).
pub fn dyn_view(b: &Body, cx: &dyn OwnCx, i: usize) -> Option<usize> {
    if b.tags.get(i) != Some(&Tag::Coerce)
        || ![Coercion::Supertrait, Coercion::RefToTraitValue]
            .iter()
            .any(|&c| b.record(b.data[i][1]).first() == Some(&(c as u32)))
    {
        return None;
    }
    let block = (i + 1..b.len().min(i + 6))
        .find(|&k| b.tags[k] == Tag::Block && b.data[k][1] == u32_of(i))?;
    let owner = block + 1;
    (b.tags.get(owner) == Some(&Tag::RefDyn)
        && b.data[owner][0] == u32_of(block)
        && cx.plain_reference(b.ty[owner]))
    .then_some(owner)
}

/// Each argument a call may keep past it, as (call, argument value): a
/// `Call` argument [`OwnCx::keeps`] says so of, and every argument of a
/// `CallValue`, whose callee is unknown.
pub fn kept_args(b: &Body, cx: &dyn OwnCx, out: &mut Vec<(u32, u32)>) {
    out.clear();
    let mut ops = Vec::new();
    for i in 0..b.len() {
        if !matches!(b.tags[i], Tag::Call | Tag::CallValue) {
            continue;
        }
        operands(b, i, &mut ops);
        for op in &ops {
            if let Role::Arg(k) = op.role
                && keeps_arg(b, cx, i, k)
            {
                out.push((u32_of(i), op.value));
            }
        }
    }
}

/// Whether call `i` (a `Call` or `CallValue`) may keep its
/// argument `k` past it, as [`kept_args`] lists it.
pub(crate) fn keeps_arg(b: &Body, cx: &dyn OwnCx, i: usize, k: u32) -> bool {
    if b.tags[i] != Tag::Call {
        return true;
    }
    b.callee(i)
        .is_none_or(|c| cx.keeps(&c, k as usize, b.call_args(i).len()))
}

/// Per reference parameter, by position, the first fields of its referent
/// a body and its callees may touch, sorted, or `None` for any part.
pub type ParamFields = Vec<(u32, Option<Vec<u32>>)>;

/// A copy of a value whose type is not `Copy`, after the passes: a `Read`
/// with mode `copy`, a capture with mode `Copy`, or a stated `Retain` of
/// a value that is no counted reference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Uncopied {
    /// The `Read`, for a capture the `Closure` that makes it, or the
    /// `Retain`.
    pub inst: u32,
    /// For a capture, its row in `Body::cap_local`.
    pub capture: Option<u32>,
    /// Whether `inst` is a `Retain`.
    pub retain: bool,
    /// The copied value's type.
    pub ty: Ty,
    /// `Maybe`: the type holds a type parameter without a `Copy` bound, so only some
    /// instances copy a non-copyable value; `No`: every instance does.
    pub copies: Tri,
}

/// What the optimized pipeline reads of one body
/// (`crates/hd_opt/DESIGN.md` §9, "What a summary says"): facts of
/// its code, never of its signature, which type checking never reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Summary {
    /// Bit k: the body may keep parameter k (receiver first) past the
    /// call. A parameter that holds a `Drop` value is always kept, so its
    /// hooks run at the callee's exit in every pipeline. Parameters past
    /// 63 are always kept; a suspending body has no summary.
    pub kept: u64,
    /// Bit k: value parameter k may hold a count and the body keeps none of it
    /// (`kept` clear), so a caller may pass it borrowed, with no count on
    /// either side (#1289). Parameters past 63 never borrow.
    pub borrows: u64,
    /// The parameter every result of the body is, unchanged: a whole read
    /// of a parameter the body never stores.
    pub returns: Option<u8>,
    /// Whether the body may write memory its caller can reach
    /// ([`WriteEffects::writes`]).
    pub writes: bool,
}

/// The locals of `b`'s own parameters, the receiver first; a closure's are
/// its sub-body's.
#[must_use]
pub fn params(b: &Body) -> Vec<u32> {
    let mut inner = vec![false; b.local_ty.len()];
    for sub in 1..b.sub_params.len() {
        for &local in b.sub_param_locals(sub) {
            inner[local as usize] = true;
        }
    }
    (0..u32_of(b.local_ty.len()))
        .filter(|&l| {
            b.local_flags[l as usize] & crate::ir::local_flags::PARAM != 0 && !inner[l as usize]
        })
        .collect()
}

/// Stage 8 (#1118): whether `Call` `call` of `b` may run its callee's
/// exclusive copy, which borrows through its parameters in `relies`
/// across calls that may write. Each such argument must be one that stage
/// 7 keeps exclusive for the call: `&` or `&mut` of a part of a local no
/// closure captures, a parameter of `b` in `own` (those its own exclusive
/// copy relies on; none in a plain body) handed on ([`forwarded_local`]),
/// or a value in `loaned` ([`exclusive_loans`]), as a `*mut T` receiver
/// of a `&mut self` method is: any other path that writes its object
/// fails that loan's check until the call returns, as for a trait slot
/// (#2948). After a local, only fields and variant payloads may follow:
/// no other dereference, no element, no top-level binding. A body with a
/// suspension point keeps the plain callee.
#[must_use]
pub fn exclusive_call(b: &Body, call: usize, relies: u64, own: u64, loaned: &[u32]) -> bool {
    if b.tags[call] != Tag::Call || b.tags.iter().any(|&t| t.is_await()) {
        return false;
    }
    let params = params(b);
    let exclusive_param =
        |l: u32| (params.iter().position(|&p| p == l)).is_some_and(|k| own & (1 << k) != 0);
    let args = b.call_args(call);
    (0..64).filter(|k| relies & (1 << k) != 0).all(|k| {
        let Some(i) = args
            .get(k)
            .and_then(|&v| Ref(v).as_inst())
            .map(|r| r.0 as usize)
        else {
            return false;
        };
        if loaned.binary_search(&args[k]).is_ok() {
            return true;
        }
        if let Some(l) = forwarded_local(b, i) {
            return exclusive_param(l);
        }
        if b.tags[i] != Tag::Ref {
            return false;
        }
        // A closure's capture is the only way to a local besides the call.
        let p = b.view(b.data[i][0]);
        matches!(p.root, Root::Local(l) if !b.cap_local.iter().any(|c| c.raw() == l))
            && p.steps(b)
                .all(|s| matches!(s, crate::ir::Proj::Field(_) | crate::ir::Proj::Variant(_)))
    })
}

/// The values of `b` that a `LoanBegin` loans exclusively, sorted: a
/// `&mut` place's (`loan_word::EXCL`) or a two-phase `&mut self`
/// receiver's at its call (`loan_word::ACTIVATE`). The loan is on the last
/// object the place crosses, and holds until the call returns
/// (`ref.excl.alias.call-loan`). Cost: one pass over `b`.
#[must_use]
pub fn exclusive_loans(b: &Body) -> Vec<u32> {
    use crate::ir::loan_word::{ACTIVATE, EXCL};
    let mut out: Vec<u32> = (0..b.len())
        .filter(|&i| b.tags[i] == Tag::LoanBegin && b.data[i][1] & (EXCL | ACTIVATE) != 0)
        .map(|i| b.data[i][0])
        .collect();
    hd_base::SliceSort::sort_stable(&mut out[..]);
    out
}

/// The local whose referent argument `i` of a call lends on, as
/// [`exclusive_call`] accepts it from a parameter: a whole read of the
/// local, or a `Ref` of a part of its referent, reached by a dereference
/// of the local or of a whole read of it, then fields and variant
/// payloads only. A parameter's exclusive copy hands its exclusivity on
/// through such an argument, so a caller that passes one needs an
/// exclusive copy of its own (`forwarded_relies` in `hd_driver`).
#[must_use]
pub fn forwarded_local(b: &Body, i: usize) -> Option<u32> {
    // The local a value reads whole.
    let whole = |i: usize| {
        let p = (b.tags[i] == Tag::Read).then(|| b.view(b.data[i][0]))?;
        if p.whole() { p.local() } else { None }
    };
    match b.tags[i] {
        Tag::Read => whole(i),
        Tag::Ref => {
            let p = b.view(b.data[i][0]);
            let mut steps = p.steps(b);
            if steps.next() != Some(crate::ir::Proj::Deref)
                || !steps
                    .all(|s| matches!(s, crate::ir::Proj::Field(_) | crate::ir::Proj::Variant(_)))
            {
                return None;
            }
            match p.root {
                Root::Local(l) => Some(l),
                Root::Value(u) => whole(u as usize),
                _ => None,
            }
        }
        _ => None,
    }
}
