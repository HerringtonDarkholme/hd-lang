//! What the Rust compiler still reads of an owned body: the facts the
//! passes are asked ([`OwnCx`]), the write effects and argument promotions
//! the inliner decides from, the count and loan statements the backend
//! lowers, and the whole-program loan analysis at link time ([`pointer`]).
//!
//! The ownership passes themselves are hd: `selfhost/src/own/run.hd` runs
//! them over one body in the optimizer stage, and
//! `selfhost/src/tir/owned/verify.hd` verifies their output.

use hd_types::Ty;

use crate::ir::{
    Body, Callee, CaptureMode, Coercion, IntrinsicOp, NONE, ReadMode, Ref, Root, Tag, Topology,
    flow, u32_of,
};

pub use loop_entry::{EntryTest, entry_test, loop_statements, loop_test};

pub mod boundary;
pub(crate) mod call_row;
mod cell_drop;
pub(crate) mod cold;
pub(crate) mod derive;
pub mod drop_flags;
pub mod full_copy;
#[cfg(test)]
pub(crate) mod test_cx;

mod effect_places;
mod lending_calls;
pub mod loans;
pub(crate) mod loop_entry;

pub mod pointer;
pub mod promote;
mod reason;
pub(crate) mod retains;
pub use cell_drop::cell_drop;
pub use retains::{provider_view, took_source};
pub mod short;
pub(crate) mod splice;
pub use splice::{BatchInsert, compact_labels, edit_batch, insert_batch, reorder};
mod storage;
pub use storage::RecursiveBindings;
pub use storage::captures as closure_captures;
pub use storage::{declarations, settle};
pub mod values;

pub(crate) use reason::CANCELLED;
#[cfg(not(target_arch = "wasm32"))]
pub use reason::check_copy_reasons;
pub use reason::{EXIT_DROP, OVERWRITTEN, Reason, copy_reasons, reason};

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

/// How a compiler-supplied call relates to raw memory. The release write
/// summary uses this to distinguish a write through an address the body made
/// from one through an address its caller may reach. Ordinary hd functions
/// have no such effect: their walked bodies supply their summaries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallMemory {
    /// No raw-memory fact beyond [`OwnCx::may_write`].
    None,
    /// The call returns a fresh allocation the caller could not reach before
    /// this body made it.
    Allocate,
    /// The call's result derives its address from argument `k`.
    Derive(u8),
    /// The call writes through argument `k`.
    Write(u8),
    /// The call reads the memory at argument `k`'s address, and no other.
    Load(u8),
    /// The call returns the address its reference argument `k` points at.
    Address(u8),
}

/// The facts the passes read besides the body (`docs/compiler/tir-v2.md`,
/// "What the passes read"): layout and signature facts, never another
/// body's.
pub trait OwnCx {
    /// The count convention of one concrete declaration/function-value input.
    fn parameter_mode(&self, _ty: Ty, _function: bool) -> ParameterMode {
        ParameterMode::Owned
    }
    /// Whether a boundary copy counts a collection's buffer in this value.
    fn copies_collection(&self, ty: Ty) -> bool {
        self.holds_coll(ty)
    }
    fn cold_parameter_transfers(&self, _item: hd_base::DefId, _ty: Ty) -> bool {
        false
    }
    /// Whether the init body `init` belongs to the module that declares
    /// the top-level binding `global`, the one module that initializes it.
    fn declares_binding(&self, _init: hd_base::DefId, _global: hd_base::DefId) -> bool {
        false
    }
    /// A resolvable internal name for an owner introduced after checking.
    fn temporary_owner_name(&self) -> hd_base::Symbol;

    /// The declared parameter count, when a source signature is available.
    fn parameter_count(&self, _item: hd_base::DefId) -> Option<usize> {
        None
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
    /// Whether `ty` has a `Drop` implementation of its own, on it or on a
    /// newtype layer of it, not only on a part: moving a part out of a
    /// value of `ty` skips that hook (`module.rt.drop.glue`). A type
    /// parameter may be unknown. The default answers no.
    fn own_drop(&self, _ty: Ty) -> Tri {
        Tri::No
    }
    /// Whether a function type declares a suspending body. This is a type
    /// fact, including for a closure whose item is its creator's item.
    fn function_suspends(&self, _ty: Ty) -> bool {
        false
    }
    /// Whether a function type's row names keys or row parameters. A call
    /// may construct a temporary context for its concrete row; an empty
    /// instance or a forwarded open context lowers no copy or release.
    fn function_has_requirement_row(&self, _ty: Ty) -> bool {
        false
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
    /// Whether the layout may be exactly one thin local reference, which
    /// counts nothing. A cold frame keeps that address's object. Open
    /// instance types may qualify.
    fn may_frame_referent(&self, _ty: Ty) -> bool {
        false
    }
    /// Whether the concrete value is exactly one counted address, with
    /// no other representation words. The default supplies no such fact.
    fn single_counted_address(&self, _ty: Ty) -> bool {
        false
    }
    /// Whether this concrete type is a thin counted reference, `*T`.
    /// This is a type fact, independent of a reference's storage or uses.
    fn thin_counted_reference(&self, _ty: Ty) -> bool {
        false
    }
    /// Whether this place is reached through an immutable local reference.
    /// The default supplies no type/projection proof.
    fn shared_place(&self, _b: &Body, _word: u32) -> bool {
        false
    }
    /// Whether place `word` reads a `Buffer`'s room pointer, its `ptr`
    /// field or that field's `address`, through fields and dereferences
    /// only. The room has one owner, the storage holding the buffer
    /// (`module.rt.buffer.not-copyable`). The default answers no.
    fn room_pointer(&self, _b: &Body, _word: u32) -> bool {
        false
    }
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
    /// Whether a function value's input of `ty` transfers its native owner
    /// (`FunctionInput::transfer`).
    fn input_transfers(&self, _ty: Ty) -> bool {
        false
    }
    /// Whether `ty` is a mutable reference.
    fn mutable_ref(&self, _ty: Ty) -> bool {
        false
    }
    /// Whether `ty` is a map.
    fn is_map(&self, _ty: Ty) -> bool {
        false
    }
    /// The item type of list type `ty`, `None` for any other type.
    fn list_element(&self, _ty: Ty) -> Option<Ty> {
        None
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
    /// `hd_resolve::intrinsics::address_reference`), never a name. The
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
    fn call_writes(&self, callee: &Callee) -> memory_effects::Writes {
        if self.may_write(callee) {
            memory_effects::Writes::EXTERNAL
        } else {
            memory_effects::Writes::default()
        }
    }

    /// The raw-memory relation of a compiler-supplied call. The default is
    /// none so a target that supplies no such calls stays conservative.
    fn call_memory(&self, _callee: &Callee) -> CallMemory {
        CallMemory::None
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
    /// Whether `ty` is a `struct`, whose value lies in the place that holds
    /// it, so a field of the place is a field of the value. The default
    /// answers no.
    fn in_place_struct(&self, _ty: Ty) -> bool {
        false
    }
    /// An in-place struct declaration's ordered field types, substituted
    /// at `ty`, including open generic fields. Unlike `parts`, this raw
    /// declaration fact does not promise that every field can be split.
    fn struct_fields(&self, _ty: Ty, out: &mut Vec<Ty>) -> bool {
        out.clear();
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
    /// [`OwnCx::parts`], and an enum's variants though it has a Drop
    /// hook: the parts drop elaboration opens (`pkg.own.elaborate`), of a
    /// value laid out in place. The default is `parts`.
    fn drop_parts(&self, ty: Ty, variant: Option<u32>, out: &mut Vec<Ty>) -> bool {
        self.parts(ty, variant, out)
    }
    /// In declaration order, whether each in-place enum variant has no
    /// counted fields or runtime Drop hook. True means the complete
    /// answer is available (an empty vector means no splittable enum).
    /// False leaves explicit cases to `parts`; it proves no default fact.
    fn empty_variants(&self, _ty: Ty, out: &mut Vec<bool>) -> bool {
        out.clear();
        false
    }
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
    /// Whether `ty` is a function value's type. Its value stays one value
    /// whichever local names it. The default answers no.
    fn function_value(&self, _ty: Ty) -> bool {
        false
    }
    /// Whether a `Closure` of type `ty` makes a closure object, an erased
    /// function value whose environment a count owns, rather than its own
    /// type's value laid out in place (`fn.closure.own-type`). Only such an
    /// object's environment may move to the maker's frame (`frame`, rule
    /// 8). The default answers no.
    fn closure_object(&self, _ty: Ty) -> bool {
        false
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

/// Structural candidate (scope, provider operand, final context call) triples.
/// Lowering must also match the selected canonical provider and the scope's
/// Release/Operand packet; a shadowed provider keeps its ordinary Drop.
#[must_use]
pub fn scoped_provider_transfers(b: &Body, topo: &Topology) -> Vec<(u32, u32, u32)> {
    call_row::transfers(b, topo)
}

pub mod return_loan;

pub mod memory_effects;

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

/// Whether instruction `i`'s value is one the passes track: an owned
/// value that may hold a counted leaf. A block's value is its owner's, and
/// a statement has none; a switch has one outside a decision tree. A
/// `borrow` read owns no count.
pub(crate) fn tracked(b: &Body, cx: &dyn OwnCx, i: usize) -> bool {
    owned_value(b, i) && cx.counted(b.ty[i])
}

/// An owned value, including one with no runtime count or drop.
pub(crate) fn owned_value(b: &Body, i: usize) -> bool {
    let t = b.ty[i];
    if t == Ty::VOID || t == Ty::NEVER || t == Ty::POISON {
        return false;
    }
    if b.is_borrow(u32_of(i)) || b.is_borrowed_coercion(u32_of(i)) {
        return false;
    }
    if matches!(
        b.tags[i],
        Tag::Block
            | Tag::Store
            | Tag::Drop
            | Tag::LoanEnd
            | Tag::Retain
            | Tag::Release
            | Tag::FlagSet
            | Tag::FlagClear
            | Tag::Defer
            | Tag::Break
            | Tag::Continue
            | Tag::Return
            | Tag::Unreachable
            | Tag::ToArm
            | Tag::Guard
            | Tag::Hole
            | Tag::Poison
    ) {
        return false;
    }
    true
}

/// Whether operand `op` of instruction `i` consumes its value
/// (`docs/compiler/tir-v2.md`, "Where values are owned"). For a block's
/// tail, `owner` is the block's owner, `NONE` for a sub-body's root.
/// Whether instruction `i` is a coercion that lends a counted reference
/// as a local one ([`OwnCx::lends`]).
/// A closure's object made in the frame lends the closure's value too
/// (`Body::closure_to_frame_fn`): the image borrows its counts.
pub(crate) fn lending_coercion(b: &Body, cx: &dyn OwnCx, i: usize) -> bool {
    Ref(b.data[i][0]).as_inst().is_some()
        && ((b.same_value_coercion(i) && cx.lends(b.ty[b.data[i][0] as usize], b.ty[i]))
            || b.closure_to_frame_fn(i)
            || dyn_view(b, cx, i).is_some())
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

pub(crate) fn argument_lends_counts(b: &Body, cx: &dyn OwnCx, i: usize, op: &Operand) -> bool {
    let Role::Arg(k) = op.role else {
        return false;
    };
    if b.tags[i] != Tag::CallValue {
        return false;
    }
    let callee = Ref(b.data[i][0]);
    let ty = b.value_ty(callee.0).unwrap_or(Ty::POISON);
    cx.function_lends_counts(ty, k as usize, b.call_args(i).len())
}

/// Whether use `op` of instruction `i` takes the value's counts, so that
/// nothing after `i` releases them: the question a `Drop`, a drop flag, a
/// known-null bit or a count's consumer asks. It is [`moves_value`] less a
/// function value's argument whose thin counts stay with the caller
/// ([`argument_lends_counts`]): the call moves the value's unique parts
/// and borrows its counts, which the caller's `Drop` releases after it.
pub(crate) fn takes_counts(b: &Body, cx: &dyn OwnCx, i: usize, op: &Operand, owner: u32) -> bool {
    moves_value(b, cx, i, op, owner) && !argument_lends_counts(b, cx, i, op)
}

/// Whether use `op` of instruction `i` moves the value out of its source
/// to another owner: the question of whether it may be read in place or
/// stay fresh. Whether its counts move too is [`takes_counts`].
pub(crate) fn moves_value(b: &Body, cx: &dyn OwnCx, i: usize, op: &Operand, owner: u32) -> bool {
    consumes_operand(b, cx, i, op, owner)
}

fn consumes_operand(b: &Body, cx: &dyn OwnCx, i: usize, op: &Operand, owner: u32) -> bool {
    match op.role {
        Role::Consume => !lending_coercion(b, cx, i),
        Role::Lend | Role::Dropped => false,
        // `NONE`: a sub-body's root, whose tail is the body's result.
        Role::Tail
            if b.sub_root.first().copied() == Some(crate::ir::u32_of(i))
                && b.sub_flags
                    .first()
                    .is_some_and(|f| f & crate::ir::sub_flags::BORROWED_RESULT != 0) =>
        {
            false
        }
        Role::Tail => owner == NONE || owner_takes_tail(b, owner, u32::try_from(i).expect("insts")),
        Role::Arg(k) => {
            let a = b.data[i][0];
            let n = b.call_args(i).len();
            match b.tags[i] {
                // A default argument's body borrows the earlier arguments
                // (invariant 15), so the call consumes them as any call does.
                Tag::Call | Tag::Await => b
                    .callee(i)
                    .is_some_and(|callee| cx.pass(&callee, k as usize, n) == Pass::Owned),
                Tag::ContextNew => b
                    .record(a)
                    .get(2 * k as usize)
                    .is_some_and(|&key| cx.trait_value(Ty(key))),
                Tag::CallValue => {
                    let fn_ty = b.value_ty(a).unwrap_or(Ty::POISON);
                    cx.pass_value(fn_ty, k as usize, n) == Pass::Owned && !lent_arg(b, i, op)
                }
                _ => false,
            }
        }
    }
}

/// Whether `op` of instruction `i` is an argument a local function's
/// default call lends ([`Body::call_lends`]): the default's closure views
/// it (`local_flags::VIEW`), and the call that follows consumes it.
pub(crate) fn lent_arg(b: &Body, i: usize, op: &Operand) -> bool {
    match op.role {
        Role::Arg(k) => b.lends_arg(i, k),
        _ => false,
    }
}

/// Each value's consumer in a body after the passes, or `NONE`: the one
/// use of a tracked value that consumes it as a statement of the value's
/// own block, or as that block's tail which the block's owner takes. This
/// is insertion's rule, which gives every other owned value a `Drop`
/// instead; a backend that emits the body reads it from here, so the two
/// always agree on which use takes a count.
pub fn consumers(b: &Body, topo: &Topology, cx: &dyn OwnCx, out: &mut Vec<u32>) {
    let n = b.len();
    let Topology {
        blk,
        owner,
        is_root,
        ..
    } = topo;
    // Per value: how many uses, and the last one with its operand.
    let mut count = vec![0u32; n];
    let mut last = vec![(NONE, None::<Operand>); n];
    let mut ops = Vec::new();
    for i in 0..n {
        operands(b, i, &mut ops);
        for op in &ops {
            // A `DefaultCall`, or a local function's default call, borrows
            // the earlier arguments before their call consumes them
            // (invariant 15): it is no use that takes one.
            if op.role == Role::Dropped || b.tags[i] == Tag::DefaultCall || lent_arg(b, i, op) {
                continue;
            }
            let v = op.value as usize;
            count[v] += 1;
            last[v] = (u32::try_from(i).expect("insts"), Some(*op));
        }
    }
    out.clear();
    out.resize(n, NONE);
    for v in 0..n {
        let (u, Some(op)) = last[v] else {
            continue;
        };
        // A borrow owns no count to give.
        if count[v] != 1 || blk[v] == NONE || b.is_borrow(u32_of(v)) || !tracked(b, cx, v) {
            continue;
        }
        let (direct, tail_owner) = if op.role == Role::Tail {
            (
                u == blk[v],
                if is_root[u as usize] {
                    NONE
                } else {
                    owner[u as usize]
                },
            )
        } else {
            (blk[u as usize] == blk[v], NONE)
        };
        if direct && consumes_operand(b, cx, u as usize, &op, tail_owner) {
            out[v] = u;
        }
    }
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

/// A capture the checker shares only because its type may not copy
/// (`local_flags::COPY_CAPTURE`) is a copy in a body whose type for it
/// copies, as an instance of `i32` does: no cell, no allocation. Nothing
/// assigns or changes the local after the capture, so the copy reads what
/// the cell would. Swift's SIL decides a closure's capture convention per
/// specialization the same way. One pass over the captures.
pub fn copy_captures(b: &mut Body, cx: &dyn OwnCx) {
    for k in 0..b.cap_local.len() {
        let l = b.cap_local[k].idx();
        if b.cap_mode[k] == CaptureMode::Shared
            && b.local_flags[l] & crate::ir::local_flags::COPY_CAPTURE != 0
            && cx.copies(b.local_ty[l]) == Tri::Yes
        {
            b.cap_mode[k] = CaptureMode::Copy;
        }
    }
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

/// The parameter every result of `b` is ([`Summary::returns`]), read
/// before the passes: each `Return` of its own sub-body and its root's
/// tail are a whole read of that parameter, which no `Store`, `Ref`,
/// change in place or shared capture touches. A root with no tail must
/// never complete.
#[must_use]
pub fn returned_param(b: &Body) -> Option<u8> {
    let whole = |v: u32| -> Option<u32> {
        let i = Ref(v).as_inst()?.0 as usize;
        let p = b.view(b.data[i][0]);
        (b.tags[i] == Tag::Read && p.whole()).then_some(p.local()?)
    };
    let root = *b.sub_root.first()? as usize;
    let mut at = match b.data[root][1] {
        NONE if b.ty[root] == Ty::NEVER => NONE,
        NONE => return None,
        tail => whole(tail)?,
    };
    let topo = Topology::new(b);
    for i in (0..b.len()).filter(|&i| b.tags[i] == Tag::Return && topo.sub[i] == 0) {
        let l = whole(b.data[i][0])?;
        if at != NONE && at != l {
            return None;
        }
        at = l;
    }
    let shared = |c: usize| b.cap_local[c].raw() == at && b.cap_mode[c].shares();
    let touched = |i: usize| {
        matches!(b.tags[i], Tag::Store | Tag::Ref)
            && b.local_in_place(b.data[i][0]).map(hd_base::LocalId::raw) == Some(at)
    };
    if (0..b.cap_local.len()).any(shared) || (0..b.len()).any(touched) {
        return None;
    }
    let k = params(b).iter().position(|&l| l == at)?;
    u8::try_from(k).ok()
}

/// Which same-body allocation an address-like value comes from. `Many` keeps
/// the analysis conservative for a value built from more than one allocation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum AllocationSeed {
    #[default]
    None,
    One(u32),
    Many,
}

impl AllocationSeed {
    fn merge(self, other: Self) -> Self {
        match (self, other) {
            (Self::None, seed) | (seed, Self::None) => seed,
            (Self::One(a), Self::One(b)) if a == b => Self::One(a),
            _ => Self::Many,
        }
    }

    fn overlaps(self, other: Self) -> bool {
        match (self, other) {
            (Self::None, _) | (_, Self::None) => false,
            (Self::One(a), Self::One(b)) => a == b,
            _ => true,
        }
    }
}

/// Whether an address-like value is derived only from an allocation this body
/// made, whether that derivation has reached an allocation, and which one.
/// `safe` without `seeded` is the optimistic edge of a loop-carried local; a
/// local is fresh only when another one of its stores supplies the seed.
#[derive(Clone, Copy, Debug, Default)]
struct AllocationOrigin {
    safe: bool,
    seeded: bool,
    seed: AllocationSeed,
}

impl AllocationOrigin {
    const NONE: Self = Self {
        safe: false,
        seeded: false,
        seed: AllocationSeed::None,
    };
    const LOOP: Self = Self {
        safe: true,
        seeded: false,
        seed: AllocationSeed::None,
    };

    fn from_seed(seed: u32) -> Self {
        Self {
            safe: true,
            seeded: true,
            seed: AllocationSeed::One(seed),
        }
    }

    fn fresh(self) -> bool {
        self.safe && self.seeded
    }
}

#[derive(Clone, Copy, Debug, Default)]
enum OriginState {
    #[default]
    New,
    Visiting,
    Done(AllocationOrigin),
}

/// The same-body allocation provenance of values and locals. It is deliberately
/// narrow: fields preserve their base, `+` and `-` preserve an address operand,
/// and [`CallMemory::Derive`] names compiler-supplied address projections.
struct AllocationOrigins<'a> {
    body: &'a Body,
    cx: &'a dyn OwnCx,
    values: Vec<OriginState>,
    locals: Vec<OriginState>,
    rooms: Vec<Option<memory_effects::Origin>>,
    /// The call anchors of the body's copies of allocator entries
    /// ([`CallMemory::Allocate`]), sorted; built on first use.
    fresh_copies: Option<Vec<u32>>,
}

impl<'a> AllocationOrigins<'a> {
    fn new(body: &'a Body, cx: &'a dyn OwnCx) -> Self {
        Self {
            body,
            cx,
            values: vec![OriginState::New; body.len()],
            locals: vec![OriginState::New; body.local_ty.len()],
            rooms: vec![None; body.len()],
            fresh_copies: None,
        }
    }

    /// Whether `Scope` `i` is the copy of an allocator entry: an inlined
    /// frame of a [`CallMemory::Allocate`] callee whose call anchor is the
    /// scope's own (`crate::inline`'s splice gives a copy's scope its
    /// call's anchor). The entry's declaration says its result names a
    /// block nothing else reaches, a promise about the call that its copy
    /// keeps: LLVM carries a call's `noalias` result onto the inlined body
    /// the same way (`AddReturnAttributes`). One pass over the frames per
    /// body, then a binary search per scope.
    fn copied_allocator(&mut self, i: usize) -> bool {
        let b = self.body;
        let Some(&anchor) = b.anchors.get(i) else {
            return false;
        };
        let cx = self.cx;
        let copies = self.fresh_copies.get_or_insert_with(|| {
            let mut out: Vec<u32> = (b.inlined.frames.iter())
                .filter(|f| {
                    flow::charge(1);
                    let callee = Callee::Item {
                        def: hd_base::DefId::from_raw(f[2]),
                        targs: hd_types::TyList::EMPTY,
                    };
                    cx.call_memory(&callee) == CallMemory::Allocate
                })
                .map(|f| f[3])
                .collect();
            hd_base::SliceSort::sort_stable(out.as_mut_slice());
            out
        });
        copies.binary_search(&anchor).is_ok()
    }

    /// The storage a raw address writes into when it derives from a
    /// `Buffer`'s room pointer (#2530): the storage holding that buffer,
    /// its one owner ([`OwnCx::room_pointer`]). A write into a local's own
    /// `List` is private, into a parameter's that parameter's. The
    /// derivations are [`Self::value`]'s, a local through its one whole
    /// store ([`effect_places::Places::single_store`]); anything else, a
    /// cycle included, is external. Memoized per value: O(N + P) a body.
    fn room(&mut self, places: &effect_places::Places, value: u32) -> memory_effects::Origin {
        use memory_effects::Origin;
        flow::charge(1);
        let Some(i) = Ref(value).as_inst().map(|v| v.0 as usize) else {
            return Origin::External;
        };
        if let Some(&Some(done)) = self.rooms.get(i) {
            return done;
        }
        self.rooms[i] = Some(Origin::External);
        let b = self.body;
        let [a, w] = b.data[i];
        let many = |this: &mut Self, values: &[u32]| {
            // An integer operand (an offset, a capacity) carries no room.
            let mut out = None;
            for &v in values {
                let o = this.room(places, v);
                if o != Origin::External {
                    out = Some(if out.is_none_or(|x| x == o) {
                        o
                    } else {
                        Origin::External
                    });
                }
            }
            out.unwrap_or(Origin::External)
        };
        let p = b.view(a);
        let origin = match b.tags[i] {
            Tag::Call => match b.callee(i).map(|c| self.cx.call_memory(&c)) {
                Some(CallMemory::Derive(k)) => (b.call_args(i).get(k as usize))
                    .map_or(Origin::External, |&v| self.room(places, v)),
                _ => Origin::External,
            },
            Tag::Read if self.cx.room_pointer(b, a) => places.source_at(b, a, i),
            Tag::Read if p.in_place(b) => match p.root {
                Root::Local(l) => (places.single_store(b, l, i))
                    .map_or(Origin::External, |v| self.room(places, v)),
                Root::Value(v) => self.room(places, v),
                _ => Origin::External,
            },
            // A conversion keeps an address, as a `u32` header word read
            // into a `usize`.
            Tag::Prim
                if matches!(
                    crate::ir::PrimOp::from_u32(a),
                    Some(crate::ir::PrimOp::Add | crate::ir::PrimOp::Sub | crate::ir::PrimOp::Conv)
                ) =>
            {
                many(self, b.record(w))
            }
            Tag::Coerce if b.row_adaptation(i).is_none() => self.room(places, a),
            Tag::NewStruct | Tag::NewTuple | Tag::CopyStruct => {
                let values: Vec<u32> = b.value_operands(i).into_iter().flatten().collect();
                many(self, &values)
            }
            Tag::Block if w != NONE => self.room(places, w),
            Tag::Scope => b
                .wrapper_value(i)
                .map_or(Origin::External, |v| self.room(places, v)),
            _ => Origin::External,
        };
        self.rooms[i] = Some(origin);
        origin
    }

    fn call_args(&self, i: usize) -> &[u32] {
        self.body.call_args(i)
    }

    fn owns_pointer_place(&mut self, word: u32, before: usize) -> bool {
        let place = self.body.view(word);
        place.in_place(self.body)
            && matches!(place.root, Root::Ptr(value) if self.fresh_before(value, before))
    }

    fn derived(&mut self, values: impl IntoIterator<Item = u32>) -> AllocationOrigin {
        let mut out = AllocationOrigin::NONE;
        for value in values {
            let origin = self.value(value);
            if origin.safe {
                out.safe = true;
                out.seeded |= origin.seeded;
                out.seed = out.seed.merge(origin.seed);
            }
        }
        out
    }

    fn local(&mut self, local: u32) -> AllocationOrigin {
        let k = local as usize;
        let Some(state) = self.locals.get(k).copied() else {
            return AllocationOrigin::NONE;
        };
        match state {
            OriginState::Visiting => return AllocationOrigin::LOOP,
            OriginState::Done(origin) => return origin,
            OriginState::New => {}
        }
        if self.body.local_flags[k] & crate::ir::local_flags::PARAM != 0 {
            self.locals[k] = OriginState::Done(AllocationOrigin::NONE);
            return AllocationOrigin::NONE;
        }
        self.locals[k] = OriginState::Visiting;
        let mut out = AllocationOrigin::LOOP;
        let mut found = false;
        for i in 0..self.body.len() {
            if self.body.tags[i] != Tag::Store {
                continue;
            }
            let place = self.body.view(self.body.data[i][0]);
            if place.local() != Some(local) {
                continue;
            }
            found = true;
            let origin = if place.whole() {
                self.value(self.body.data[i][1])
            } else {
                AllocationOrigin::NONE
            };
            out.safe &= origin.safe;
            out.seeded |= origin.seeded;
            out.seed = out.seed.merge(origin.seed);
        }
        if !found {
            out = AllocationOrigin::NONE;
        }
        // A safe, unseeded answer may be the open edge of a mutual local
        // cycle. Recompute it after the outer local has found its seed.
        self.locals[k] = if out.safe && !out.seeded {
            OriginState::New
        } else {
            OriginState::Done(out)
        };
        out
    }

    fn value(&mut self, value: u32) -> AllocationOrigin {
        let Some(inst) = Ref(value).as_inst() else {
            return AllocationOrigin::NONE;
        };
        let i = inst.0 as usize;
        let Some(state) = self.values.get(i).copied() else {
            return AllocationOrigin::NONE;
        };
        match state {
            OriginState::Visiting => return AllocationOrigin::LOOP,
            OriginState::Done(origin) => return origin,
            OriginState::New => {}
        }
        self.values[i] = OriginState::Visiting;
        let [a, w] = self.body.data[i];
        let origin = match self.body.tags[i] {
            Tag::Call => self
                .body
                .callee(i)
                .map_or(AllocationOrigin::NONE, |callee| {
                    match self.cx.call_memory(&callee) {
                        CallMemory::Allocate => AllocationOrigin::from_seed(u32_of(i)),
                        CallMemory::Derive(k) => self
                            .call_args(i)
                            .get(k as usize)
                            .copied()
                            .map_or(AllocationOrigin::NONE, |v| self.value(v)),
                        CallMemory::None
                        | CallMemory::Write(_)
                        | CallMemory::Load(_)
                        | CallMemory::Address(_) => AllocationOrigin::NONE,
                    }
                }),
            Tag::Read => {
                let place = self.body.view(a);
                if place.in_place(self.body) {
                    match place.root {
                        Root::Local(local) => self.local(local),
                        Root::Value(value) => self.value(value),
                        _ => AllocationOrigin::NONE,
                    }
                } else {
                    AllocationOrigin::NONE
                }
            }
            Tag::Prim
                if matches!(
                    crate::ir::PrimOp::from_u32(a),
                    Some(crate::ir::PrimOp::Add | crate::ir::PrimOp::Sub)
                ) =>
            {
                self.derived(self.body.record(w).to_vec())
            }
            Tag::Coerce if self.body.row_adaptation(i).is_none() => self.value(a),
            Tag::NewStruct | Tag::NewTuple | Tag::CopyStruct => self
                .body
                .value_operands(i)
                .map_or(AllocationOrigin::NONE, |values| self.derived(values)),
            Tag::Block if w != NONE => self.value(w),
            Tag::Scope if self.copied_allocator(i) => AllocationOrigin::from_seed(u32_of(i)),
            _ => AllocationOrigin::NONE,
        };
        self.values[i] = if origin.safe && !origin.seeded {
            OriginState::New
        } else {
            OriginState::Done(origin)
        };
        origin
    }

    /// Whether `value` still names only same-body storage just before
    /// instruction `before`. A whole local binding merely carries the value;
    /// any earlier consuming store, construction or call can make the
    /// allocation reachable from another value and ends its freshness.
    fn fresh_before(&mut self, value: u32, before: usize) -> bool {
        let origin = self.value(value);
        if !origin.fresh() || origin.seed == AllocationSeed::None {
            return false;
        }
        let mut ops = Vec::new();
        for i in 0..before {
            if self.body.tags[i] == Tag::Store {
                let place = self.body.view(self.body.data[i][0]);
                if place.whole() && matches!(place.root, Root::Local(_)) {
                    continue;
                }
            }
            operands(self.body, i, &mut ops);
            for op in &ops {
                // A move, not a count question: a callee that borrows the
                // counts still holds the value and may keep it reachable.
                if op.role == Role::Tail || !moves_value(self.body, self.cx, i, op, NONE) {
                    continue;
                }
                if self.value(op.value).seed.overlaps(origin.seed) {
                    return false;
                }
            }
        }
        true
    }
}

/// Indexes of one immutable body, shared by promotion's small range
/// queries and interprocedural summaries. Building is O(N + P + L);
/// a query visits only its range and its projection/operand words.
/// Rebuild after changing the body. No call effect is cached: each query
/// reads the current policy, including a recursive component's summaries.
pub struct EffectIndex {
    places: effect_places::Places,
    suspends: bool,
    lending_calls: std::sync::OnceLock<lending_calls::Calls>,
    aliases: std::sync::OnceLock<Vec<memory_effects::ValueSource>>,
}

impl EffectIndex {
    #[must_use]
    pub fn new(body: &Body) -> Self {
        let places = effect_places::Places::new(body);
        let suspends = body.tags.iter().any(|&tag| {
            flow::charge(1);
            tag.is_await()
        });
        Self {
            places,
            suspends,
            lending_calls: std::sync::OnceLock::new(),
            aliases: std::sync::OnceLock::new(),
        }
    }

    /// The same body's cached transparent value identities, in SSA order.
    pub fn value_sources(&self, body: &Body) -> &[memory_effects::ValueSource] {
        self.aliases.get_or_init(|| {
            (0..body.len())
                .map(|i| self.places.value_source(body, i))
                .collect()
        })
    }
}

enum EffectIndexRef<'a> {
    Owned(Box<EffectIndex>),
    Shared(&'a EffectIndex),
}

pub struct WriteEffects<'a> {
    body: &'a Body,
    index: EffectIndexRef<'a>,
    promotion: std::cell::OnceCell<promote::Census>,
}

impl std::ops::Deref for WriteEffects<'_> {
    type Target = EffectIndex;
    fn deref(&self) -> &EffectIndex {
        match &self.index {
            EffectIndexRef::Owned(index) => index,
            EffectIndexRef::Shared(index) => index,
        }
    }
}

impl<'a> WriteEffects<'a> {
    #[must_use]
    pub fn new(body: &'a Body) -> Self {
        Self {
            body,
            index: EffectIndexRef::Owned(Box::new(EffectIndex::new(body))),
            promotion: std::cell::OnceCell::new(),
        }
    }

    /// Shares structural indexes of this exact immutable body across concrete
    /// summary contexts. No body or index vectors are cloned.
    #[must_use]
    pub fn indexed(body: &'a Body, index: &'a EffectIndex) -> Self {
        Self {
            body,
            index: EffectIndexRef::Shared(index),
            promotion: std::cell::OnceCell::new(),
        }
    }

    /// A sparse concrete view: unreachable rows and independently proved
    /// read-only calls need no body rewrite. Empty views preserve all rows.
    #[must_use]
    pub fn equation_in(
        &self,
        cx: &dyn OwnCx,
        active: &[bool],
        read_only_calls: &[bool],
    ) -> memory_effects::BodyEffects {
        use memory_effects::{BodyEffects, CallEffect, Transfer, Writes};
        let b = self.body;
        let census = self
            .lending_calls
            .get_or_init(|| lending_calls::Calls::new(b));
        let lending = census.lending(b, cx);
        let mut origins = AllocationOrigins::new(b, cx);
        let mut out = BodyEffects {
            direct: Writes::default(),
            calls: Vec::new(),
        };
        for (i, &consumer) in lending.iter().enumerate() {
            if active.get(i) == Some(&false) || read_only_calls.get(i) == Some(&true) {
                continue;
            }
            flow::charge(1);
            let [a, _] = b.data[i];
            if b.tags[i] == Tag::CallValue {
                out.direct.join(Writes::EXTERNAL);
                continue;
            }
            if b.tags[i] == Tag::Call {
                if let Some(callee) = b.callee(i) {
                    match cx.call_memory(&callee) {
                        CallMemory::None => {
                            let arguments = b
                                .call_args(i)
                                .iter()
                                .take(64)
                                .map(|&value| self.places.reference_source(value))
                                .collect();
                            out.calls.push(CallEffect {
                                instruction: crate::ir::u32_of(i),
                                callee,
                                transfer: Transfer::Arguments(arguments),
                            });
                        }
                        CallMemory::Allocate
                        | CallMemory::Derive(_)
                        | CallMemory::Load(_)
                        | CallMemory::Address(_) => {}
                        CallMemory::Write(k) => {
                            let address = origins.call_args(i).get(k as usize).copied();
                            if !address.is_some_and(|value| origins.fresh_before(value, i)) {
                                out.direct.join(address.map_or(Writes::EXTERNAL, |value| {
                                    origins.room(&self.places, value).writes()
                                }));
                            }
                        }
                    }
                } else {
                    out.direct.join(Writes::EXTERNAL);
                }
                continue;
            }
            if !write_at(self, i, &|_| true, Some(&mut origins)) {
                continue;
            }
            let mut writes = match b.tags[i] {
                Tag::Store | Tag::FlagSet | Tag::FlagClear | Tag::Read | Tag::Ref => match b
                    .view(a)
                    .root
                {
                    Root::Ptr(p) if b.view(a).in_place(b) => origins.room(&self.places, p).writes(),
                    _ => self.places.source_at(b, a, i).writes(),
                },
                // The string operations and the passes' own write nothing.
                Tag::Intrinsic
                    if !matches!(IntrinsicOp::from_u32(a), None | Some(IntrinsicOp::Item)) =>
                {
                    Writes::default()
                }
                _ => Writes::EXTERNAL,
            };
            // Releasing the previous counted/Drop-bearing value can run
            // external destruction even when its slot is private. Its
            // replacement has the destination's checked type.
            if b.tags[i] == Tag::Store && writes.parameters != 0 {
                let value = Ref(b.data[i][1]);
                let ty = value.as_inst().map_or_else(
                    || {
                        b.consts
                            .get((value.0 & !Ref::CONST_BIT) as usize)
                            .map_or(Ty::POISON, |v| v.0)
                    },
                    |v| b.ty[v.0 as usize],
                );
                if cx.counted(ty) || cx.holds_drop(ty) != Tri::No {
                    writes = Writes::EXTERNAL;
                }
            }
            if b.tags[i] == Tag::Ref
                && consumer != NONE
                && read_only_calls.get(consumer as usize) == Some(&true)
            {
                continue;
            }
            if b.tags[i] == Tag::Ref
                && consumer != NONE
                && let Some(callee) = b.callee(consumer as usize)
            {
                out.calls.push(CallEffect {
                    instruction: consumer,
                    callee,
                    transfer: Transfer::Any(writes),
                });
            } else {
                out.direct.join(writes);
            }
        }
        out
    }

    #[must_use]
    pub fn in_range(
        &self,
        mut range: std::ops::Range<usize>,
        may_write: &dyn Fn(&Callee) -> bool,
    ) -> bool {
        range.any(|i| {
            flow::charge(1);
            write_at(self, i, may_write, None)
        })
    }
}

fn write_at(
    effects: &WriteEffects<'_>,
    i: usize,
    may_write: &dyn Fn(&Callee) -> bool,
    mut origins: Option<&mut AllocationOrigins<'_>>,
) -> bool {
    let b = effects.body;
    let place = |word| effects.places.get(b, word);
    let [a, w] = b.data[i];

    match b.tags[i] {
        Tag::Store | Tag::FlagSet | Tag::FlagClear => {
            !place(a)
                && !origins
                    .as_mut()
                    .is_some_and(|origins| origins.owns_pointer_place(a, i))
        }
        // A move out of a place the body does not own, a read of a
        // pointer's target among them, since `Ptr.read` moves its value
        // out (`module.rt.ptr.read`).
        Tag::Read => {
            w == ReadMode::Move as u32
                && !place(a)
                && !origins
                    .as_mut()
                    .is_some_and(|origins| origins.owns_pointer_place(a, i))
        }
        // A shared loan only computes an address.
        Tag::Ref => {
            w & crate::ir::ref_word::MUT != 0
                && !place(a)
                && !origins
                    .as_mut()
                    .is_some_and(|origins| origins.owns_pointer_place(a, i))
        }
        Tag::Intrinsic => {
            matches!(IntrinsicOp::from_u32(a), None | Some(IntrinsicOp::Item))
        }
        // Concrete call-memory effects are dispatched once in equation_in.
        // The range-only query supplies its own conservative call policy.
        Tag::Call => b.callee(i).is_none_or(|callee| may_write(&callee)),
        Tag::CallValue | Tag::DefaultCall | Tag::ProviderGet | Tag::With | Tag::ContextNew => true,
        t => t.is_await(),
    }
}

#[cfg(test)]
pub(crate) mod tests {

    use super::{Pass, Tri};
    use crate::ir::{Body, BodyKind, Callee, Providers, ReadMode, Tag, TirBuilder, local_flags};

    use hd_base::{DefId, LocalId, NodeIdx, Symbol};
    use hd_types::{Ty, TyList};

    /// Whether running `b` writes memory its caller can see.
    pub(crate) fn writes(b: &Body, cx: &dyn super::OwnCx) -> bool {
        (super::WriteEffects::new(b).equation_in(cx, &[], &[]))
            .evaluate(|callee| cx.call_writes(callee))
            .any()
    }

    /// A list type: counted, and changed in place by a push.
    const LIST: Ty = Ty(1_000_000);
    /// A counted type declared `!Copy`.
    const UNIQ: Ty = Ty(1_000_001);
    /// A counted type that holds a type parameter without a `Copy` bound.
    const OPEN: Ty = Ty(1_000_002);
    /// A non-copyable value with no counted fields or drop hook.
    const UNCOUNTED: Ty = Ty(1_000_003);
    const LOCAL_REF: Ty = Ty(1_000_004);
    /// A counted non-copyable value with a `Drop` hook.
    pub(crate) const HOOKED: Ty = Ty(1_000_005);

    /// `string` and `LIST` are counted; callee 9 takes its argument as a value
    /// parameter, callee 8 by reference.
    pub(crate) struct Cx;

    impl super::OwnCx for Cx {
        fn temporary_owner_name(&self) -> hd_base::Symbol {
            hd_base::Symbol::NONE
        }
        /// Only `HOOKED` holds a `Drop` hook.
        fn holds_drop(&self, ty: Ty) -> super::Tri {
            if ty == HOOKED {
                super::Tri::Yes
            } else {
                super::Tri::No
            }
        }

        // The default answers that a body suspends: these bodies have no
        // point, and run plain only as an entry root.
        fn entry_root(&self, _: DefId) -> bool {
            true
        }
        fn counted(&self, ty: Ty) -> bool {
            crate::ir::flow::charge(1);
            ty == Ty::STRING || ty == LIST || ty == UNIQ || ty == OPEN || ty == HOOKED
        }
        fn plain_reference(&self, ty: Ty) -> bool {
            ty == LOCAL_REF
        }
        fn pass(&self, callee: &Callee, _: usize, _: usize) -> Pass {
            match callee {
                Callee::Item { def, .. } if *def == DefId::from_raw(9) => Pass::Owned,
                _ => Pass::Lent,
            }
        }
        fn pass_value(&self, _: Ty, _: usize, _: usize) -> Pass {
            Pass::Owned
        }
        fn may_write(&self, _: &Callee) -> bool {
            true
        }
        fn parts(&self, _: Ty, _: Option<u32>, _: &mut Vec<Ty>) -> bool {
            false
        }
        fn received(&self, _: DefId, _: usize, _: usize) -> Pass {
            Pass::Owned
        }
        fn holds_coll(&self, ty: Ty) -> bool {
            ty == LIST
        }
        fn local_ref_param(&self, _: DefId, _: usize, _: usize) -> bool {
            true
        }
        fn copies(&self, ty: Ty) -> Tri {
            match ty {
                UNIQ | UNCOUNTED | HOOKED => Tri::No,
                OPEN => Tri::Maybe,
                _ => Tri::Yes,
            }
        }
    }

    fn call(b: &mut TirBuilder, def: u32, args: &[crate::ir::Ref], ty: Ty) -> crate::ir::Ref {
        let callee = Callee::Item {
            def: DefId::from_raw(def),
            targs: TyList::EMPTY,
        };
        b.call(&callee, args, Providers::None, ty, NodeIdx::from_raw(1))
    }

    fn local(b: &mut TirBuilder, flags: u16) -> LocalId {
        b.local(Ty::STRING, Symbol::from_raw(0), flags, NodeIdx::from_raw(1))
    }

    /// A call's result that an owned argument takes moves into it; a
    /// result that only a borrowed argument reads is dropped after it.
    #[test]
    fn shared_effect_queries_keep_call_policy_dynamic() -> Result<(), String> {
        let n = NodeIdx::from_raw(1);
        let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
        let block = b.open_block();
        call(&mut b, 8, &[], Ty::VOID);
        let root = b.close_block(block, None, Ty::VOID, n);
        let body = b.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
        let effects = super::WriteEffects::new(&body);
        let writing = std::cell::Cell::new(false);
        let policy = |_: &Callee| writing.get();
        assert!(!effects.in_range(0..body.len(), &policy));
        writing.set(true);
        assert!(effects.in_range(0..body.len(), &policy));
        writing.set(false);
        assert!(!effects.in_range(0..body.len(), &policy));
        Ok(())
    }

    struct LocalRefs;
    crate::own_cx!(
        LocalRefs,
        [
            temporary_owner_name,
            counted,
            pass,
            pass_value,
            may_write,
            parts,
            received,
            holds_coll
        ],
        {
            fn holds_drop(&self, ty: Ty) -> super::Tri {
                super::OwnCx::holds_drop(&Cx, ty)
            }
            fn holds_local_ref(&self, ty: Ty) -> bool {
                ty == LOCAL_REF
            }
            fn call_memory(&self, callee: &Callee) -> super::CallMemory {
                if matches!(callee, Callee::Item { def, .. } if def.raw() == 20) {
                    super::CallMemory::Address(0)
                } else {
                    super::CallMemory::None
                }
            }
        }
    );

    #[test]
    fn write_equations_count_linear_body_and_alias_work() -> Result<(), String> {
        use super::memory_effects::Writes;
        use crate::ir::{Place, PlaceRoot, Proj};
        let run = |width: usize, depth: usize| -> Result<usize, String> {
            let n = NodeIdx::from_raw(1);
            let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
            let block = b.open_block();
            let parameter = b.local(LOCAL_REF, Symbol::NONE, local_flags::PARAM, n);
            let replacement = b.const_value(Ty::I32, 7);
            for _ in 0..width {
                let mut alias = parameter;
                for _ in 0..depth {
                    let value = b.get(alias, crate::ir::ReadMode::Copy, LOCAL_REF, n);
                    alias = b.local(LOCAL_REF, Symbol::NONE, 0, n);
                    b.set(alias, value, n);
                }
                let place = b.place(&Place {
                    root: PlaceRoot::Local(alias),
                    proj: vec![Proj::Deref],
                });
                b.emit(Tag::Store, place, replacement.0, Ty::VOID, n);
            }
            let root = b.close_block(block, None, Ty::VOID, n);
            let body = b.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
            let (equation, work) = crate::ir::flow::work::measure(|| {
                super::WriteEffects::new(&body).equation_in(&LocalRefs, &[], &[])
            });
            assert_eq!(equation.direct, Writes::parameter(0));
            assert!(work <= 40 * body.len(), "{width}x{depth}: {work}");
            Ok(work)
        };
        let n = run(250, 20)?;
        let four_n = run(1_000, 20)?;
        assert!(four_n <= 5 * n, "n: {n}; 4n: {four_n}");
        run(20, 1_000)?;
        Ok(())
    }

    /// #2530: a raw write through an address derived from a parameter's
    /// room pointer is that parameter's, and one through an unknown
    /// address or a list a call filled stays external. Each walk visits a
    /// value once: work linear across width 1 to 1000 and depth 1 to 20.
    #[test]
    fn raw_writes_name_their_owner_in_linear_work() -> Result<(), String> {
        use super::memory_effects::Writes;
        use crate::ir::{Place, PlaceRoot, PrimOp, Proj, ref_word};
        struct Raw;
        crate::own_cx!(
            Raw,
            [
                temporary_owner_name,
                counted,
                pass,
                pass_value,
                may_write,
                parts,
                received,
                holds_coll
            ],
            {
                fn room_pointer(&self, b: &Body, word: u32) -> bool {
                    b.view(word).steps(b).last() == Some(Proj::Field(0))
                }
                fn call_memory(&self, callee: &Callee) -> super::CallMemory {
                    match callee {
                        Callee::Item { def, .. } if def.raw() == 20 => {
                            super::CallMemory::Address(0)
                        }
                        Callee::Item { def, .. } if def.raw() == 21 => super::CallMemory::Load(0),
                        _ => super::CallMemory::None,
                    }
                }
                fn holds_drop(&self, _: Ty) -> super::Tri {
                    super::Tri::No
                }
                fn holds_local_ref(&self, _: Ty) -> bool {
                    false
                }
            }
        );
        // The address's source: 0 a room, 1 unknown, 2 the header of a
        // list a call filled.
        let (ptr, unknown) = (0, 1);
        let cases = [(1, 1, 0), (1000, 1, 0), (1, 20, 0), (1000, 20, 0)];
        let cases = cases
            .into_iter()
            .chain([(1, 1, 1), (1000, 1, 2), (1, 20, 2)]);
        for (width, depth, source) in cases {
            let n = NodeIdx::from_raw(1);
            let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
            let block = b.open_block();
            let parameter = b.local(Ty::I32, Symbol::NONE, local_flags::PARAM, n);
            let local = b.local(LIST, Symbol::NONE, 0, n);
            let value = call(&mut b, 7, &[], LIST);
            b.set(local, value, n);
            let one = b.const_value(Ty::I32, 1);
            for _ in 0..width {
                let mut address = if source == ptr {
                    let word = b.place(&Place {
                        root: PlaceRoot::Local(parameter),
                        proj: vec![Proj::Deref, Proj::Field(0)],
                    });
                    b.emit(Tag::Read, word, ReadMode::Use as u32, Ty::I32, n)
                } else if source == unknown {
                    call(&mut b, 8, &[], Ty::I32)
                } else {
                    let word = b.place(&Place::local(local));
                    let reference = b.emit(Tag::Ref, word, ref_word::LOCAL, LIST, n);
                    let address = call(&mut b, 20, &[reference], Ty::I32);
                    call(&mut b, 21, &[address], Ty::I32)
                };
                for _ in 0..depth {
                    address = b.prim(PrimOp::Add as u32, &[address, one], Ty::I32, n);
                }
                let word = b.place(&Place {
                    root: PlaceRoot::Ptr(address),
                    proj: vec![],
                });
                b.emit(Tag::Store, word, one.0, Ty::VOID, n);
            }
            let root = b.close_block(block, None, Ty::VOID, n);
            let body = b.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
            let (effects, work) = crate::ir::flow::work::measure(|| {
                super::WriteEffects::new(&body).equation_in(&Raw, &[], &[])
            });
            let expected = match source {
                0 => Writes::parameter(0),
                _ => Writes::EXTERNAL,
            };
            assert_eq!(effects.direct, expected, "{width}x{depth} {source}");
            assert!(
                work <= 64 + 16 * (body.len() + body.local_ty.len()),
                "{width}x{depth}: {work}"
            );
        }
        Ok(())
    }

    #[test]
    fn many_promotion_windows_share_one_linear_body_index() -> Result<(), String> {
        use crate::ir::{Place, PlaceRoot, Proj, ref_word};
        for (width, depth) in [(1, 1), (1000, 1), (1, 20), (1000, 20)] {
            let n = NodeIdx::from_raw(1);
            let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
            let block = b.open_block();
            let parameter = b.local(Ty::I32, Symbol::NONE, local_flags::PARAM, n);
            let mut calls = Vec::new();
            for _ in 0..width {
                let word = b.place(&Place {
                    root: PlaceRoot::Local(parameter),
                    proj: vec![Proj::Deref],
                });
                let argument = b.emit(Tag::Ref, word, ref_word::LOCAL, Ty::I32, n);
                let private = b.local(Ty::I32, Symbol::NONE, 0, n);
                let word = b.place(&Place::local(private));
                let mut address = b.emit(Tag::Ref, word, ref_word::LOCAL, Ty::I32, n);
                for _ in 0..depth {
                    let alias = b.local(Ty::I32, Symbol::NONE, 0, n);
                    b.set(alias, address, n);
                    address = b.get(alias, crate::ir::ReadMode::Copy, Ty::I32, n);
                }
                let word = b.place(&Place {
                    root: PlaceRoot::Value(address),
                    proj: vec![Proj::Deref],
                });
                let zero = b.const_value(Ty::I32, 0);
                b.emit(Tag::Store, word, zero.0, Ty::VOID, n);
                calls.push(call(&mut b, 8, &[argument], Ty::VOID).0 as usize);
            }
            let root = b.close_block(block, None, Ty::VOID, n);
            let body = b.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
            let (effects, work) = crate::ir::flow::work::measure(|| {
                let effects = super::WriteEffects::new(&body);
                for call in calls {
                    assert_eq!(
                        super::promote::inline_args(&effects, call, 1, false, &|_| false),
                        1
                    );
                }
                effects
            });
            assert!(
                work <= 16 * (body.len() + body.local_ty.len()),
                "{width}x{depth}: {work}"
            );
            assert!(effects.promotion.get().is_some());
        }
        Ok(())
    }

    /// [`Cx`] for a body that does not suspend, which has a summary.
    struct Flat;

    crate::own::test_cx::own_cx!(
        Flat,
        [
            temporary_owner_name,
            counted,
            pass,
            pass_value,
            may_write,
            parts,
            received,
            holds_coll
        ],
        {
            fn suspending(&self, _: DefId) -> bool {
                false
            }

            fn holds_drop(&self, _: Ty) -> Tri {
                Tri::No
            }
        }
    );

    /// A flat context whose four small definition IDs model the raw-memory
    /// relations used by the write-summary tests below.
    struct Memory;

    crate::own::test_cx::own_cx!(
        Memory,
        [
            temporary_owner_name,
            counted,
            pass_value,
            parts,
            received,
            holds_coll
        ],
        lent = [may_write],
        {
            fn pass(&self, callee: &Callee, k: usize, n: usize) -> Pass {
                match callee {
                    Callee::Item { def, .. } if def.raw() == 13 => Pass::Owned,
                    _ => Cx.pass(callee, k, n),
                }
            }

            fn call_memory(&self, callee: &Callee) -> super::CallMemory {
                match callee {
                    Callee::Item { def, .. } => match def.raw() {
                        10 => super::CallMemory::Allocate,
                        11 => super::CallMemory::Derive(0),
                        12 => super::CallMemory::Write(0),
                        _ => super::CallMemory::None,
                    },
                    Callee::TraitMethod { .. } => super::CallMemory::None,
                }
            }

            fn suspending(&self, _: DefId) -> bool {
                false
            }
        }
    );

    /// The writes walk: a store to a local writes nothing the caller
    /// reaches; one through a parameter's reference or to a top-level
    /// binding does, and so does a call that may write.
    #[test]
    fn writes_are_stores_the_caller_reaches_and_calls_that_may_write() {
        use crate::ir::{Place, PlaceRoot, Proj};
        let n = NodeIdx::from_raw(1);
        let writes = |root: Option<PlaceRoot>, proj: Vec<Proj>, calls: bool| {
            let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
            let blk = b.open_block();
            let p = local(&mut b, local_flags::PARAM);
            let v = b.get(p, crate::ir::ReadMode::Copy, Ty::STRING, n);
            let root = root.unwrap_or(PlaceRoot::Local(p));
            let word = b.place(&Place { root, proj });
            b.emit(Tag::Store, word, v.0, Ty::VOID, n);
            if calls {
                call(&mut b, 7, &[], Ty::VOID);
            }
            let root = b.close_block(blk, None, Ty::VOID, n);
            writes(&b.finish(root, &[]).expect("verifies"), &Flat)
        };
        let global = PlaceRoot::Global(DefId::from_raw(5), Ty::STRING);
        assert!(!writes(None, vec![], false));
        assert!(writes(None, vec![Proj::Deref, Proj::Field(0)], false));
        assert!(writes(Some(global), vec![], false));
        assert!(writes(None, vec![], true));
    }

    /// A raw write stays local only until a consuming operation can carry its
    /// allocation elsewhere. Taking a different fresh allocation does not
    /// taint the one the write reaches.
    #[test]
    fn a_taken_allocation_is_no_longer_fresh_at_a_later_raw_write() {
        let n = NodeIdx::from_raw(1);
        let writes = |take_same: bool, take_other: bool| {
            let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
            let blk = b.open_block();
            let value = local(&mut b, 0);
            let allocation = call(&mut b, 10, &[], Ty::STRING);
            b.set(value, allocation, n);
            let held = b.get(value, crate::ir::ReadMode::Copy, Ty::STRING, n);
            let address = call(&mut b, 11, &[held], Ty::prim(hd_types::Prim::Usize));
            if take_other {
                let other = call(&mut b, 10, &[], Ty::STRING);
                call(&mut b, 13, &[other], Ty::VOID);
            }
            if take_same {
                let taken = b.get(value, crate::ir::ReadMode::Copy, Ty::STRING, n);
                call(&mut b, 13, &[taken], Ty::VOID);
            }
            call(&mut b, 12, &[address], Ty::VOID);
            let root = b.close_block(blk, None, Ty::VOID, n);
            writes(&b.finish(root, &[]).expect("verifies"), &Memory)
        };
        assert!(!writes(false, false));
        assert!(writes(true, false));
        assert!(!writes(false, true));
    }
}
