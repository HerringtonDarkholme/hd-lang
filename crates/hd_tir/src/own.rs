//! The ownership pipeline (`docs/compiler/tir-v2.md`, "The ownership
//! passes") decides read modes, drops and count statements for one body
//! after checking and before emission. Checked TIR has marked reads
//! (invariant 26) and no ownership statements (invariant 22); the result
//! satisfies invariant 23
//! ([`crate::ir::verify_owned`]). [`run`] executes these stages in order:
//!
//! - **Prepare places and values:** forward returned loans, normalize local
//!   references, expand struct copies, bind temporaries, remove local aliases,
//!   forward values, and place late operand reads. Each structural rewrite
//!   materializes before the next stage reads its changed instructions.
//! - **Insert ownership:** frame/cell analysis and storage planning feed
//!   insertion's initial read modes and lifetime ends.
//! - **Derive and optimize:** moves out of places, which apply their own
//!   edits first, then borrowing, moves, capture moves, known-null and
//!   arm drops share one edit batch. Self-store narrowing and
//!   copied-parameter lending then consume the materialized result, each
//!   applying its own edits when needed.
//! - **Finalize counts:** plain-reference loan ends, overwritten-value
//!   releases, borrowed-result retains, and operation/boundary counts. The
//!   latter three share one splice; stable edit order puts a result's retain
//!   before its operation cleanup. Normalize anchors and check non-Copy reads.
//!
//! There are twelve possible materialization boundaries, including the
//! optional place-move, self-store and copied-parameter rewrites. Empty batches do not
//! rebuild. The main analyses reuse dense instruction/local tables in
//! [`OwnScratch`]; edits retain stable instruction numbers within a batch.
//! Frame-use queries analyze an immutable body and discard sparse marks;
//! insertion applies those marks after the same analysis, without a clone.
//!
//! The late [`pointer`] analysis is separate from this per-body pipeline:
//! it reads resolved whole-program facts at link time and returns loan tables.

use hd_types::Ty;

use crate::ir::{
    Body, Callee, CaptureMode, Coercion, IntrinsicOp, NONE, ReadMode, Ref, Root, Tag, Topology,
    flow, u32_of,
};
use crate::replay;

pub use loop_entry::{EntryTest, entry_test, loop_statements, loop_test};

pub(crate) mod abi;
pub(crate) mod append_copy;
pub(crate) mod arguments;
mod asked;
pub use asked::Asked;
pub mod boundary;
pub(crate) mod cache;
pub(crate) mod call_args;
pub(crate) mod call_row;
pub(crate) mod capture_env;
pub(crate) mod captures;
pub mod census;
pub(crate) mod child;
pub(crate) mod cold;
pub(crate) mod cold_row;
pub(crate) mod context;
pub(crate) mod copy_struct;
pub(crate) mod counts;
pub(crate) mod derive;
pub mod drop_flags;
mod elaborate;
pub(crate) mod frame;
pub mod full_copy;
pub(crate) mod join_results;
mod local_refs;
#[cfg(test)]
pub(crate) mod test_cx;
pub use frame::store_finds_empty;
mod effect_places;
mod insert;
mod known;
mod late;
mod lending_calls;
mod lent;
mod lent_moves;
pub mod loans;
pub(crate) mod loop_entry;
mod moves;
#[cfg(feature = "test-utils")]
pub use moves::part_hook_guard;
pub(crate) mod overwrites;
pub(crate) mod parameter_copy;
pub(crate) mod parts;
mod place_moves;
mod plain;
pub mod pointer;
pub mod promote;
mod reason;
mod ref_copy;
pub(crate) mod referent;
pub(crate) mod retains;
pub use retains::{provider_view, took_source};
pub(crate) mod scopes;
pub use elaborate::{cell_drop, elaborate};
mod self_store;
pub mod short;
pub(crate) mod splice;
pub use splice::{BatchInsert, compact_labels, edit_batch, insert_batch, reorder};
mod storage;
pub mod tail;
mod temporaries;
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
    /// `&dyn`, which counts nothing (`own/plain.rs`). The default answers no.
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
    /// a release summary names them ([`OwnScratch::param_fields`]), false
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
    /// hook: the parts drop elaboration opens (`own::elaborate`), of a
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

/// Whether `Read` `i` reads all of a local holding a counted reference
/// as a local one (`ref.convert.lend`, a read the checker typed with the
/// local reference's type): it lends the local, which never moves
/// there and lives until the read value's last use (`frame`, rule 5).
pub(crate) fn lending_read(b: &Body, cx: &dyn OwnCx, i: usize) -> bool {
    if b.tags[i] != Tag::Read {
        return false;
    }
    let p = b.view(b.data[i][0]);
    p.whole()
        && matches!(p.root, crate::ir::Root::Local(l)
            if cx.lends(b.local_ty[l as usize], b.ty[i]))
}

/// The values instruction `i` lends as local references that its own
/// value may point through, into `out`: a lending coercion's operand
/// ([`lending_coercion`]), and each counted reference a call lends whose
/// result holds a local reference (`ref.dep.call`): the result may point
/// into what that reference refers to. Each comes with the values under it
/// that same-value coercions read ([`lend_through_coercions`]). What each
/// one refers to must live until the last use of `i`'s value.
pub(crate) fn lent_values(b: &Body, cx: &dyn OwnCx, i: usize, out: &mut Vec<u32>) {
    out.clear();
    if lending_coercion(b, cx, i) {
        lend_through_coercions(b, b.data[i][0], out);
        return;
    }
    if !matches!(b.tags[i], Tag::Call | Tag::CallValue)
        || !cx.holds_ref(b.ty[i])
        || cx.counted_refs_only(b.ty[i])
    {
        return;
    }
    let mut ops = Vec::new();
    operands(b, i, &mut ops);
    for op in &ops {
        let v = op.value;
        if Ref(v).as_inst().is_some()
            && matches!(op.role, Role::Arg(_))
            && cx.counted_refs_only(b.ty[v as usize])
            // A count question: while the caller holds the count, the
            // referent lives as long as the caller keeps the argument.
            && !takes_counts(b, cx, i, op, NONE)
        {
            lend_through_coercions(b, v, out);
        }
    }
}

/// Pushes lent value `v`, then each value under it that a chain of
/// same-value coercions (`*mut T` weakened to `*T`) reads: a coercion is
/// the value it reads, so what `v` refers to is that value's referent
/// too, and a read under it is lent (#3116).
fn lend_through_coercions(b: &Body, v: u32, out: &mut Vec<u32>) {
    out.push(v);
    let mut c = v as usize;
    while b.same_value_coercion(c)
        && let Some(operand) = Ref(b.data[c][0]).as_inst().map(|o| o.0 as usize)
    {
        out.push(u32_of(operand));
        c = operand;
    }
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

/// The tables the passes reuse across bodies: the driver keeps one for
/// the whole run (`docs/compiler/tir-v2.md`, "Data layout of the passes").
#[derive(Default)]
pub struct OwnScratch {
    temporaries: temporaries::Tables,
    /// The block structure of the body the passes run over: before
    /// insertion's edits, then after them for the passes that follow.
    pub(crate) topo: Topology,
    pub(crate) derive: derive::Tables,
    pub(crate) frame: frame::Tables,
    pub(crate) insert: insert::Tables,
    pub(crate) known: known::Tables,
    pub(crate) late: late::Tables,
    pub(crate) moves: moves::Tables,
    paths: crate::ir::paths::Paths,
    lent_moves: flow::Flow,
    place_moves: place_moves::Tables,
    pub(crate) splice: splice::Tables,
    pub(crate) values: values::Tables,
    /// The copy verifier's findings in the body the passes ran over last.
    pub(crate) uncopied: Vec<Uncopied>,
}

impl OwnScratch {
    /// Bit k: exclusive mode borrowed a read through reference parameter k
    /// across a call that may write, in the body the passes ran over last;
    /// in release, for a plain body, that it would have (a probe that
    /// changes no decision).
    #[must_use]
    pub fn relies(&self) -> u64 {
        self.derive.relies
    }

    /// Per reference parameter of the body the passes ran over last, by
    /// position: the first fields of its referent the body and its callees
    /// may touch, or `None` for any part.
    #[must_use]
    pub fn param_fields(&self) -> ParamFields {
        self.place_moves.param_fields()
    }

    /// The copies of a non-copyable value the copy verifier found in the
    /// body the passes ran over last ([`uncopied`]).
    #[must_use]
    pub fn uncopied(&self) -> &[Uncopied] {
        &self.uncopied
    }
}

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

/// The copy verifier (`docs/compiler/ownership.md#raw-buffers`, "Raw Buffers"):
/// after the passes, no `Read` of a non-copyable type has mode `copy`
/// and no closure captures one by copy, since a copy is a retain of what
/// the value owns. Nor does any stated `Retain` count a non-copyable value
/// directly, in a generated body (a once-cell's cached result) as in any
/// other: only a counted reference `*T` to one shares it. A copy into
/// the frame takes no count, so it is no such copy: a frame environment's
/// capture, and the read a closure's object made in the frame copies
/// (`Body::closure_to_frame_fn`), whose local keeps the counts. Every
/// finding goes to `out`, in instruction order. Two passes over the
/// body's instructions, one over its captures.
pub fn uncopied(b: &Body, cx: &dyn OwnCx, out: &mut Vec<Uncopied>) {
    out.clear();
    // The reads a frame-made object copies: few, so a list.
    let imaged: Vec<u32> = (0..b.len())
        .filter(|&i| b.closure_to_frame_fn(i))
        .filter_map(|i| Ref(b.data[i][0]).as_inst().map(|v| v.0))
        .collect();
    let mut last = (Ty::VOID, Tri::Yes);
    let mut copies = |t: Ty| {
        if last.0 != t {
            last = (t, cx.copies(t));
        }
        last.1
    };
    for i in 0..b.len() {
        match b.tags[i] {
            Tag::Read if b.data[i][1] == ReadMode::Copy as u32 && !imaged.contains(&u32_of(i)) => {
                let c = copies(b.ty[i]);
                if c != Tri::Yes {
                    out.push(Uncopied {
                        inst: u32_of(i),
                        capture: None,
                        retain: false,
                        ty: b.ty[i],
                        copies: c,
                    });
                }
            }
            Tag::Closure if !moves::frame_env(b, i) => {
                let rec = b.record(b.data[i][1]);
                let (start, len) = (rec[0], rec[1]);
                for k in start..start + len {
                    let mode = b.cap_mode.get(k as usize);
                    let local = b.cap_local.get(k as usize);
                    let (Some(CaptureMode::Copy), Some(l)) = (mode, local) else {
                        continue;
                    };
                    let t = b.local_ty[l.idx()];
                    let c = copies(t);
                    if c != Tri::Yes {
                        out.push(Uncopied {
                            inst: u32_of(i),
                            capture: Some(k),
                            retain: false,
                            ty: t,
                            copies: c,
                        });
                    }
                }
            }
            Tag::Retain => {
                let Some(t) = retained_ty(b, i) else {
                    continue;
                };
                let counted = cx.pool().is_some_and(|p| {
                    matches!(p.get(t), hd_types::TyData::Ref { counted: true, .. })
                });
                let c = copies(t);
                if !counted && c != Tri::Yes {
                    out.push(Uncopied {
                        inst: u32_of(i),
                        capture: None,
                        retain: true,
                        ty: t,
                        copies: c,
                    });
                }
            }
            _ => {}
        }
    }
}

/// The type of the value stated `Retain` `i` copies: a value's second
/// owner, or a once-cell's cached result, which the cell and each caller
/// hold. `None` for a count an ABI boundary transfers (a parameter's at
/// entry, a row, a child), which leaves one owner, and for the retain of
/// a `Read copy`, which that read's own finding reports.
fn retained_ty(b: &Body, i: usize) -> Option<Ty> {
    use crate::ir::count::{At, Info, Part};
    let info = Info::read(b, i)?;
    match (info.at, info.part) {
        (At::Value, Part::Result) => {
            let target = b.data[i][0];
            let read_copy = crate::ir::Ref(target).as_inst().is_some_and(|v| {
                let v = v.0 as usize;
                b.tags[v] == Tag::Read && b.data[v][1] == ReadMode::Copy as u32
            });
            if read_copy { None } else { b.value_ty(target) }
        }
        (At::CacheRead | At::CacheWrite, Part::Result) => {
            b.sub_root.first().map(|&r| b.ty[r as usize])
        }
        _ => None,
    }
}

/// The checker's `borrow` of a value an instance copies, as a generic
/// `T` read at `i32` or `string`, becomes a `copy`: whether a read of a
/// `Copy` value takes a count is the passes' question (#3095, Q1). A `borrow` of a value no instance copies stays: it takes
/// no count, and its place outlives its value (invariant 26). So does a
/// `borrow` whose value nothing uses: no read of a value, but the mark
/// that keeps a place alive to a cleanup suite (`crate::inline`).
///
/// Every read comes marked, by the checker or by the pass that made it
/// (invariant 26): an unmarked `use` is refused.
fn copy_borrows(b: &mut Body, cx: &dyn OwnCx) -> Result<(), String> {
    let mut copied = Vec::new();
    for i in 0..b.len() {
        if b.tags[i] != Tag::Read {
            continue;
        }
        let w = b.data[i][1];
        if w == ReadMode::Use as u32 {
            return Err(format!(
                "instruction {i}: a `Read` reached the ownership passes unmarked"
            ));
        }
        if w == ReadMode::Borrow as u32 && cx.copies(b.ty[i]) == Tri::Yes {
            copied.push(i);
        }
    }
    if copied.is_empty() {
        return Ok(());
    }
    let mut used = vec![false; b.len()];
    let mut ops = Vec::new();
    for i in 0..b.len() {
        operands(b, i, &mut ops);
        for op in &ops {
            used[op.value as usize] = true;
        }
    }
    for i in copied {
        if used[i] {
            b.data[i][1] = ReadMode::Copy as u32;
        }
    }
    Ok(())
}

/// Each place rooted at a `borrow` read's value is the read's own place,
/// extended: after `%v = Read borrow [$l .a]`, `[%v as .Some .0]` is
/// `[$l .a as .Some .0]`, as MIR projects the matched place itself, not a
/// temporary of it; a borrow of a part of a value, `[%t as .Ok .0]`, the
/// same. So is each place rooted at a binding local whose one
/// `Store` is of such a read and that no closure captures, as a match
/// guard's view of its payload (`flow.match.guard.borrow`). A move out of
/// a payload is then a partial move of `$l`, which drop elaboration
/// follows, and the place reads what the borrow reads: nothing changes it
/// while the borrow's value lives (invariant 26). The read and the store
/// stay for their other uses, a scrutinee's test. One pass in instruction
/// order, as a place's root comes first; O(instructions).
fn lend_places(b: &mut Body) {
    use crate::ir::{Place, PlaceRoot};
    if !(0..b.len()).any(|i| b.is_borrow(u32_of(i))) {
        return;
    }
    // Each local's whole stores, or `NONE` when anything else may change it.
    let mut stores = vec![0u32; b.local_ty.len()];
    for i in 0..b.len() {
        if b.tags[i] == Tag::Store
            && let Some(l) = b.view(b.data[i][0]).local()
        {
            stores[l as usize] = stores[l as usize].saturating_add(1);
        }
    }
    for c in &b.cap_local {
        stores[c.idx()] = NONE;
    }
    let mut lent: hd_base::HashMap<u32, Place> = hd_base::HashMap::default();
    let mut held: hd_base::HashMap<u32, Place> = hd_base::HashMap::default();
    for i in 0..b.len() {
        let tag = b.tags[i];
        let borrow = tag == Tag::Read && b.data[i][1] == ReadMode::Borrow as u32;
        if tag.operands().0 != crate::ir::Op::Place
            || (lent.is_empty() && !borrow)
            || (b.data[i][0] & crate::ir::place::BARE_LOCAL != 0
                && !borrow
                && tag != Tag::Store
                && !held.contains_key(&(b.data[i][0] & !crate::ir::place::BARE_LOCAL)))
        {
            continue;
        }
        let Some(mut p) = b.decode_place(b.data[i][0]) else {
            continue;
        };
        let base = match p.root {
            PlaceRoot::Value(r) => r.as_inst().and_then(|v| lent.get(&v.0)),
            PlaceRoot::Local(l) if tag != Tag::Store || !p.proj.is_empty() => held.get(&l.raw()),
            _ => None,
        };
        // A reference addresses memory: a part of a value has none.
        let addressable = |q: &Place| {
            tag != Tag::Ref
                || !matches!(q.root, PlaceRoot::Value(_))
                || q.proj.contains(&crate::ir::Proj::Deref)
        };
        if let Some(base) = base.filter(|q| addressable(q)) {
            let mut whole = base.clone();
            whole.proj.extend_from_slice(&p.proj);
            b.data[i][0] = match (whole.root, whole.proj.is_empty(), whole.words()) {
                (PlaceRoot::Local(l), true, _) => l.raw() | crate::ir::place::BARE_LOCAL,
                (_, _, Some(words)) => b.push_record(&words),
                (_, _, None) => continue,
            };
            p = whole;
        }
        let rooted = match p.root {
            PlaceRoot::Local(_) => true,
            PlaceRoot::Value(r) => r.as_inst().is_some(),
            _ => false,
        };
        if borrow && rooted {
            lent.insert(u32_of(i), p);
        } else if tag == Tag::Store
            && let (PlaceRoot::Local(l), true) = (p.root, p.proj.is_empty())
            && stores[l.idx()] == 1
            && let Some(at) = lent.get(&b.data[i][1])
        {
            held.insert(l.raw(), at.clone());
        }
    }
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

/// Runs the pipeline documented above over every sub-body. Dependent
/// structural stages materialize their edits before the next reader;
/// derivation through arm drops share one batch, as do final count producers.
/// The copy verifier ([`uncopied`]) leaves its findings in `scratch`.
/// Malformed insertion or splice inputs return their structural error.
pub fn run(b: &mut Body, cx: &dyn OwnCx, scratch: &mut OwnScratch) -> Result<(), String> {
    recorded("own", b, cx, |b, cx, rec| {
        let done = stages(b, cx, rec, scratch);
        if rec.on() && done.is_ok() {
            rec.given("relies", scratch.relies());
            rec.given("param_fields", scratch.param_fields());
            rec.given("uncopied", scratch.uncopied());
            rec.given("kept", derive::kept(b, cx, &scratch.derive));
        }
        done
    })
}

/// Runs pass `name`, which reads the program through `cx`, recorded when
/// recording is on.
fn recorded<R: replay::Put>(
    name: &'static str,
    b: &mut Body,
    cx: &dyn OwnCx,
    run: impl FnOnce(&mut Body, &dyn OwnCx, &replay::Rec<'_>) -> R,
) -> R {
    replay::pass(
        || cx.names(),
        name,
        b,
        |b, rec| {
            if rec.on() {
                run(b, &Asked { cx, rec }, rec)
            } else {
                run(b, cx, rec)
            }
        },
    )
}

/// The stages of [`run`], each recorded as a pass of its own.
fn stages(
    b: &mut Body,
    cx: &dyn OwnCx,
    rec: &replay::Rec<'_>,
    scratch: &mut OwnScratch,
) -> Result<(), String> {
    rec.stage("own.copy_borrows", b, |b| copy_borrows(b, cx))?;
    rec.stage("own.lent_moves", b, |b| {
        scratch.paths.clear();
        lent_moves::run(b, cx, &mut scratch.lent_moves, &mut scratch.paths);
    });
    rec.stage("own.lend_places", b, lend_places);
    rec.stage("own.copy_captures", b, |b| copy_captures(b, cx));
    rec.stage("own.scopes", b, scopes::lower)?;
    rec.stage("own.return_loan", b, |b| return_loan::forward_places(b, cx));
    rec.stage("own.local_refs", b, |b| {
        local_refs::run(b, cx, &mut scratch.topo, &mut scratch.splice)
    })?;
    rec.stage("own.copy_struct", b, |b| {
        copy_struct::expand(b, cx, &mut scratch.topo, &mut scratch.splice)
    })?;
    rec.stage("own.temporaries", b, |b| {
        temporaries::run(
            b,
            cx,
            &mut scratch.topo,
            &mut scratch.temporaries,
            &mut scratch.splice,
        )
    })?;
    rec.stage("own.aliases", b, |b| {
        values::aliases(
            b,
            cx,
            &mut scratch.topo,
            &mut scratch.values,
            &mut scratch.splice,
        )
    })?;
    rec.stage("own.forward", b, |b| {
        values::forward(
            b,
            cx,
            &mut scratch.topo,
            &mut scratch.values,
            &mut scratch.splice,
        )
    })?;
    rec.stage("own.late", b, |b| {
        late::run(
            b,
            &mut scratch.topo,
            cx,
            &mut scratch.late,
            &mut scratch.splice,
        )
    })?;
    rec.stage("own.share_counters", b, |b| {
        loans::share_counters(b, cx.temporary_owner_name())
    })?;
    rec.stage("own.insert", b, |b| insert::run(b, cx, scratch))?;
    rec.stage("own.place_moves", b, |b| {
        let done = move_places(b, cx, scratch);
        rec.given(
            "empty_stores_out",
            scratch.place_moves.empty_stores.as_slice(),
        );
        done
    })?;
    rec.stage("own.derive", b, |b| {
        rec.given("empty_stores", scratch.place_moves.empty_stores.as_slice());
        let done = derive_modes(b, cx, scratch);
        rec.given("empty_stores_out", scratch.known.empty_stores.as_slice());
        rec.given("relies", scratch.relies());
        done
    })?;
    if self_store::applies(b) {
        rec.stage("own.self_store", b, |b| {
            rec.given("empty_stores", scratch.known.empty_stores.as_slice());
            scratch.topo.build(b);
            scratch.splice.clear();
            self_store::run(b, cx, &scratch.topo, &mut scratch.splice);
            splice::apply(b, &scratch.topo, &mut scratch.splice)?;
            scratch.splice.remap(&mut scratch.known.empty_stores);
            rec.given("empty_stores_out", scratch.known.empty_stores.as_slice());
            Ok::<(), String>(())
        })?;
    }
    rec.stage("own.lend_parameters", b, |b| {
        rec.given("empty_stores", scratch.known.empty_stores.as_slice());
        if rec.on() {
            rec.given("unlendable", derive::unlendable(&scratch.derive));
        }
        let done = lend_parameters(b, cx, scratch);
        rec.given("empty_stores_out", scratch.known.empty_stores.as_slice());
        done
    })?;
    rec.stage("own.loan_ends", b, |b| plain::loan_ends(b, cx));
    rec.stage("own.counts", b, |b| {
        rec.given("empty_stores", scratch.known.empty_stores.as_slice());
        state_counts(b, cx, scratch)
    })?;
    rec.stage("own.drop_flags", b, |b| {
        scratch.topo.build(b);
        scratch.splice.clear();
        drop_flags::run(b, cx, &scratch.topo, &mut scratch.splice);
        splice::apply(b, &scratch.topo, &mut scratch.splice)
    })?;
    // Resident backend slots no longer require per-point serialized rows.
    // Keep the wire column readable for older artifacts and diagnostics.
    uncopied(b, cx, &mut scratch.uncopied);
    Ok(())
}

/// Moves out of places, applied before the derivation reads the body.
/// Leaves its block structure in `scratch.topo`.
fn move_places(b: &mut Body, cx: &dyn OwnCx, scratch: &mut OwnScratch) -> Result<(), String> {
    scratch.topo.build(b);
    scratch.splice.clear();
    if place_moves::run(
        b,
        &scratch.topo,
        cx,
        &mut scratch.place_moves,
        &mut scratch.paths,
        &mut scratch.splice,
    ) {
        splice::apply(b, &scratch.topo, &mut scratch.splice)?;
        scratch.splice.remap(&mut scratch.place_moves.empty_stores);
        scratch.topo.build(b);
    }
    Ok(())
}

/// The borrow derivation, the moves, the known-null values and the arm
/// drops, whose edits are one batch, over [`move_places`]' block structure.
fn derive_modes(b: &mut Body, cx: &dyn OwnCx, scratch: &mut OwnScratch) -> Result<(), String> {
    let (topo, edits) = (&scratch.topo, &mut scratch.splice);
    derive::run(b, topo, cx, &mut scratch.derive);
    derive::apply(b, topo, &scratch.derive, edits);
    moves::run(b, topo, cx, &mut scratch.moves, edits);
    known::run(b, topo, cx, &mut scratch.known, edits);
    (scratch.known.empty_stores).extend_from_slice(&scratch.place_moves.empty_stores);
    known::place_arm_drops(b, &scratch.known, edits);
    splice::apply(b, topo, edits)?;
    edits.remap(&mut scratch.known.empty_stores);
    Ok(())
}

/// Copied parameters lent. Leaves the block structure in `scratch.topo`.
fn lend_parameters(b: &mut Body, cx: &dyn OwnCx, scratch: &mut OwnScratch) -> Result<(), String> {
    scratch.topo.build(b);
    scratch.splice.clear();
    if derive::lend_copied_parameters(
        b,
        cx,
        &scratch.topo,
        &mut scratch.derive,
        &mut scratch.splice,
    ) {
        splice::apply(b, &scratch.topo, &mut scratch.splice)?;
        scratch.splice.remap(&mut scratch.known.empty_stores);
        scratch.topo.build(b);
    }
    Ok(())
}

/// The overwritten values' releases, the borrowed results' retains and the
/// operations' counts, one batch over the block structure in `scratch`.
fn state_counts(b: &mut Body, cx: &dyn OwnCx, scratch: &mut OwnScratch) -> Result<(), String> {
    scratch.splice.clear();
    overwrites::plan(
        b,
        cx,
        &scratch.topo,
        &scratch.known.empty_stores,
        &mut scratch.splice,
    );
    retains::plan(b, cx, &scratch.topo, &mut scratch.splice)?;
    counts::run(b, cx, &scratch.topo, &mut scratch.splice)?;
    overwrites::anchor(b);
    Ok(())
}

/// Each use of what may point into a frame local that a mutable reference
/// outliving its one call may write, as (instruction, local), sorted: the only
/// places such a reference can write it. One that dies with its call writes
/// at its `Ref`, by its own path.
pub(crate) fn frame_reference_uses(
    b: &Body,
    topo: &Topology,
    cx: &dyn OwnCx,
    out: &mut Vec<(u32, u32)>,
) {
    let n = b.len();
    let frame_mut = crate::ir::ref_word::MUT | crate::ir::ref_word::FRAME;
    if !(0..n).any(|i| b.tags[i] == Tag::Ref && b.data[i][1] & frame_mut == frame_mut) {
        return;
    }
    let (mut counts, mut last) = (vec![0; n], vec![NONE; n]);
    let mut ops = Vec::new();
    for i in 0..n {
        operands(b, i, &mut ops);
        for op in &ops {
            if op.role != Role::Dropped {
                counts[op.value as usize] += 1;
                last[op.value as usize] = u32_of(i);
            }
        }
    }
    let calls = derive::local_lending_calls(b, cx, &counts, &last);
    let mut wanted = vec![false; b.local_ty.len()];
    for (i, &call) in calls.iter().enumerate() {
        if b.tags[i] == Tag::Ref
            && b.data[i][1] & crate::ir::ref_word::MUT != 0
            && b.data[i][1] & crate::ir::ref_word::FRAME != 0
            && let Some(l) = b.local_in_place(b.data[i][0])
            && call == NONE
        {
            wanted[l.idx()] = true;
        }
    }
    if !wanted.contains(&true) {
        return;
    }
    let mut t = frame::Tables::default();
    // Ending a reference reads nothing through it.
    frame::Query::Frames.uses(b, topo, cx, &mut t, |i, l, in_frame, kind| {
        if in_frame
            && kind == frame::UseKind::Access
            && wanted[l as usize]
            && !matches!(b.tags[i as usize], Tag::Drop | Tag::LoanEnd)
        {
            out.push((i, l));
        }
    });
    hd_base::SliceSort::sort_stable(&mut out[..]);
    out.dedup();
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

/// Whether the place at parameter `l`, with steps `s`, lies behind a `&T`
/// or `&mut T` parameter of a body that can have an exclusive copy: an
/// exclusive call leaves nothing else able to reach it.
pub(crate) fn exclusive_place(b: &Body, cx: &dyn OwnCx, l: u32, s: &[u32]) -> bool {
    let params = params(b);
    s.first() == Some(&crate::ir::DEREF)
        && matches!(
            b.kind,
            crate::ir::BodyKind::Fn | crate::ir::BodyKind::DeriveInstance
        )
        && !b.tags.iter().any(|&tag| tag.is_await())
        && params
            .iter()
            .position(|&p| p == l)
            .is_some_and(|k| cx.local_ref_param(b.item, k, params.len()))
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

    /// Whether the body may write memory its caller can reach
    /// ([`Summary::writes`]): a store or move of a place that is not its
    /// own, a `&mut` reference of one, a call `cx` says may write, or a call
    /// it cannot name (a function value, a trait value, the host, a
    /// provider, a default, a suspension). A shared reference writes
    /// nothing. A place is its own when it is rooted at a local or a fresh
    /// value (a copy included), through the reads that name their place or
    /// an exact local-reference alias. Unknown references, further
    /// dereferences and pointer roots remain conservative.
    #[must_use]
    pub fn writes(&self, cx: &dyn OwnCx) -> bool {
        self.equation(cx)
            .evaluate(|callee| cx.call_writes(callee))
            .any()
    }

    /// One structural equation for a component's effect worklist. Call facts
    /// remain edges; immutable-element lending keeps its conditional call edge.
    #[must_use]
    pub fn equation(&self, cx: &dyn OwnCx) -> memory_effects::BodyEffects {
        self.equation_in(cx, &[], &[])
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

/// A single whole-body or range query. Repeated range queries should share
/// a [`WriteEffects`] index rather than rebuilding O(N + P) for each range.
#[must_use]
pub fn writes_in(
    b: &Body,
    range: std::ops::Range<usize>,
    may_write: &dyn Fn(&Callee) -> bool,
) -> bool {
    WriteEffects::new(b).in_range(range, may_write)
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

/// The summary of `b` after [`run`] over it, from the borrow pass's tables
/// in `scratch`, with `returns` from [`returned_param`] of the body before
/// the passes. `None` for a body that is no function's, or that suspends.
#[must_use]
pub fn summary(
    b: &Body,
    cx: &dyn OwnCx,
    scratch: &OwnScratch,
    returns: Option<u8>,
) -> Option<Summary> {
    let (kept, borrows) = derive::kept(b, cx, &scratch.derive)?;
    Some(Summary {
        kept,
        borrows,
        returns,
        writes: true,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use std::fmt::Write as _;

    use super::{OwnScratch, Pass, Tri};
    use crate::ir::{
        Body, BodyKind, Callee, NONE, Providers, ReadMode, Tag, TirBuilder, local_flags,
        verify_owned,
    };
    use hd_base::SliceSort as _;
    use hd_base::{DefId, LocalId, NodeIdx, Symbol};
    use hd_types::{Ty, TyList};

    /// The verifier must reject a missing, duplicated or misplaced packet.
    pub(super) fn check_packet_position(b: &Body, i: usize, cx: &dyn super::OwnCx) {
        use super::splice;
        use crate::ir::{Topology, u32_of};

        let topo = Topology::new(b);
        let target = b.data[i][0] as usize;
        let after = topo.pos[target] + 1;
        for (case, remove, insert) in [
            ("missing", true, None),
            ("duplicate", false, Some(after)),
            ("misplaced", true, Some(0)),
        ] {
            let mut wrong = b.clone();
            let mut edits = splice::Tables::default();
            if remove {
                edits.remove(u32_of(i));
            }
            if let Some(pos) = insert {
                edits.insert(
                    topo.blk[target],
                    pos,
                    b.tags[i],
                    b.data[i],
                    Ty::VOID,
                    b.syn[i],
                );
            }
            splice::apply(&mut wrong, &topo, &mut edits).unwrap();
            assert!(!verify_owned(&wrong, cx).is_empty(), "{case} packet");
        }
    }

    /// States `b`'s count packets under `cx`, then checks the owned body:
    /// the fixture every count-packet module's tests share.
    pub(crate) fn state(b: &mut Body, cx: &dyn super::OwnCx) {
        let topo = crate::ir::Topology::new(b);
        let edits = &mut super::splice::Tables::default();
        super::counts::run(b, cx, &topo, edits).unwrap();
        let errors = verify_owned(b, cx);
        assert!(errors.is_empty(), "{errors:?}");
    }

    /// Asserts that the owned verifier rejects `b` with count statement
    /// `i` broken in each way its contract forbids: each of `infos` as its
    /// packet, the other action (`Retain` and `Release` swapped), the
    /// body's root as its point, and the statement removed, repeated after
    /// itself, or moved before its point.
    pub(crate) fn assert_contract_enforced(
        b: &Body,
        i: usize,
        infos: &[crate::ir::count::Info],
        cx: &dyn super::OwnCx,
    ) {
        let rejected = |wrong: &Body, what: &str| {
            assert!(!verify_owned(wrong, cx).is_empty(), "{what} was accepted");
        };
        for &info in infos {
            let mut wrong = b.clone();
            wrong.data[i][1] = info.write(&mut wrong);
            rejected(&wrong, &format!("{info:?}"));
        }
        let mut wrong = b.clone();
        wrong.tags[i] = match b.tags[i] {
            Tag::Retain => Tag::Release,
            _ => Tag::Retain,
        };
        rejected(&wrong, "the other action");
        let mut wrong = b.clone();
        wrong.data[i][0] = wrong.sub_root[0];
        rejected(&wrong, "the root as its point");
        assert_placement_enforced(b, i, cx);
    }

    /// Asserts that the owned verifier rejects `b` with count statement
    /// `i` removed, repeated after itself, or moved before its point.
    pub(crate) fn assert_placement_enforced(b: &Body, i: usize, cx: &dyn super::OwnCx) {
        for mode in ["removed", "repeated", "moved"] {
            let mut wrong = b.clone();
            let topo = crate::ir::Topology::new(&wrong);
            let target = wrong.data[i][0] as usize;
            let mut edits = super::splice::Tables::default();
            if mode != "repeated" {
                edits.remove(crate::ir::u32_of(i));
            }
            if mode != "removed" {
                let at = if mode == "repeated" {
                    topo.pos[i] + 1
                } else {
                    topo.pos[target]
                };
                let (tag, data) = (wrong.tags[i], wrong.data[i]);
                edits.insert(topo.blk[target], at, tag, data, Ty::VOID, NodeIdx::NONE);
            }
            super::splice::apply(&mut wrong, &topo, &mut edits).unwrap();
            assert!(!verify_owned(&wrong, cx).is_empty(), "{mode} was accepted");
        }
    }

    /// Asserts that the owned verifier reports a bundle's `Release` at
    /// `release` as absent or repeated when it is removed, repeated, or
    /// separated from its point by a copy of `b`'s first call.
    pub(crate) fn assert_bundle_adjacent(b: &Body, release: usize) {
        for mode in ["removed", "repeated", "separated"] {
            let mut wrong = b.clone();
            let topo = crate::ir::Topology::new(&wrong);
            let point = wrong.data[release][0] as usize;
            let mut edits = super::splice::Tables::default();
            let (blk, after) = (topo.blk[point], topo.pos[point] + 1);
            match mode {
                "removed" => edits.remove(crate::ir::u32_of(release)),
                "repeated" => {
                    let data = wrong.data[release];
                    edits.insert(blk, after, Tag::Release, data, Ty::VOID, NodeIdx::NONE);
                }
                _ => {
                    let call = wrong.tags.iter().position(|&t| t == Tag::Call).unwrap();
                    let data = wrong.data[call];
                    edits.insert(blk, after, Tag::Call, data, Ty::VOID, NodeIdx::NONE);
                }
            }
            super::splice::apply(&mut wrong, &topo, &mut edits).unwrap();
            let errors = verify_owned(&wrong, &Cx);
            assert!(
                errors.iter().any(|e| e.what.contains("absent or repeated")),
                "{mode}: {errors:?}"
            );
        }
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

    /// A once-cell hands out its cached result with a stated `Retain`
    /// (`At::CacheRead`): a copy, so the result must copy or be a counted
    /// reference. The copy verifier reports one of a non-copyable type,
    /// in a generated body as in any other.
    #[test]
    fn a_cached_result_that_does_not_copy_is_an_uncopied_retain() {
        use crate::ir::count::{At, Info, Part};
        let n = NodeIdx::NONE;
        for (ty, found) in [(UNIQ, true), (Ty::STRING, false)] {
            let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
            let block = b.open_block();
            let value = call(&mut b, 7, &[], ty);
            let root = b.close_block(block, Some(value), ty, n);
            let record = Info::new(At::CacheRead, Part::Result, 0).write(b.body_mut());
            b.emit(Tag::Retain, root.0, record, Ty::VOID, n);
            let body = b
                .finish_tolerating(root, &[], &[22])
                .expect("cached result TIR");
            let mut out = Vec::new();
            super::uncopied(&body, &Cx, &mut out);
            assert_eq!(out.iter().any(|s| s.retain && s.ty == ty), found, "{ty:?}");
        }
    }

    fn call(b: &mut TirBuilder, def: u32, args: &[crate::ir::Ref], ty: Ty) -> crate::ir::Ref {
        let callee = Callee::Item {
            def: DefId::from_raw(def),
            targs: TyList::EMPTY,
        };
        b.call(&callee, args, Providers::None, ty, NodeIdx::from_raw(1))
    }

    /// A body of one root block built by `f`, run through the passes and
    /// verified, as one line per instruction in block order.
    fn passes(f: impl FnOnce(&mut TirBuilder) -> Option<crate::ir::Ref>, ty: Ty) -> String {
        passes_in(&Cx, f, ty)
    }

    /// [`passes`] with facts `cx`.
    fn passes_in(
        cx: &dyn super::OwnCx,
        f: impl FnOnce(&mut TirBuilder) -> Option<crate::ir::Ref>,
        ty: Ty,
    ) -> String {
        let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
        let blk = b.open_block();
        let tail = f(&mut b);
        let root = b.close_block(blk, tail, ty, NodeIdx::from_raw(1));
        let mut body = b.finish(root, &[]).expect("verifies");
        crate::own::test_cx::run(&mut body, cx, &mut OwnScratch::default()).expect("passes");
        let errs = verify_owned(&body, cx);
        assert!(errs.is_empty(), "{errs:?}\n{}", show(&body));
        show(&body)
    }

    /// Each instruction's tag and its place or value operands, in index
    /// order, then the exit set.
    pub(crate) fn show(b: &Body) -> String {
        let mut out = String::new();
        let mut ops = Vec::new();
        for i in 0..b.len() {
            let tag = b.tags[i];
            let mut line = format!("%{i} {}", tag.name());
            if matches!(
                tag,
                Tag::Read | Tag::Drop | Tag::LoanEnd | Tag::Store | Tag::Ref
            ) && let Some(p) = b.decode_place(b.data[i][0])
            {
                if tag == Tag::Read
                    && let Some(m) = ReadMode::from_u32(b.data[i][1])
                {
                    line.push_str(&format!(" {m:?}").to_lowercase());
                }
                if tag == Tag::Ref && b.data[i][1] & crate::ir::ref_word::TAKES != 0 {
                    line.push_str(" take");
                }
                if tag == Tag::Ref && b.data[i][1] & crate::ir::ref_word::FRAME != 0 {
                    line.push_str(" frame");
                }
                let _ = write!(line, " {p}");
                if tag == Tag::Store {
                    let _ = write!(line, " %{}", b.data[i][1]);
                }
            } else if tag == Tag::Block {
                let ms: Vec<String> = b
                    .record(b.data[i][0])
                    .iter()
                    .map(|m| format!("%{m}"))
                    .collect();
                let _ = write!(line, " [{}]", ms.join(" "));
                if b.data[i][1] != NONE {
                    let _ = write!(line, " -> %{}", b.data[i][1]);
                }
            } else {
                super::operands(b, i, &mut ops);
                for op in &ops {
                    let _ = write!(line, " %{}", op.value);
                }
            }
            out.push_str(&line);
            out.push('\n');
        }
        for (s, l) in &b.exit_drops {
            let _ = writeln!(out, "exit {} ${}", s.raw(), l.raw());
        }
        for (at, v) in b.cancel_releases() {
            let _ = writeln!(out, "cancel %{at} releases %{v}");
        }
        out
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
                super::WriteEffects::new(&body).equation(&LocalRefs)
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
            let (effects, work) =
                crate::ir::flow::work::measure(|| super::WriteEffects::new(&body).equation(&Raw));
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

    #[test]
    fn a_value_is_consumed_by_its_one_owned_use_or_dropped_after_its_last() {
        let text = passes(
            |b| {
                let s = call(b, 7, &[], Ty::STRING);
                call(b, 9, &[s], Ty::VOID);
                let t = call(b, 7, &[], Ty::STRING);
                call(b, 8, &[t], Ty::VOID);
                None
            },
            Ty::VOID,
        );
        assert_eq!(
            text,
            "%0 Call\n%1 Call %0\n%2 Call\n%3 Call %2\n%4 Drop [%2]\n%5 Block [%0 %1 %2 %3 %4]\n"
        );
    }

    /// A local read twice: insertion copies both reads and drops the local
    /// after its last access, the second read; move turns that read into a
    /// move and deletes the drop. The parameter likewise. The local, empty
    /// at the exit, leaves the exit set (known-null); the parameter stays,
    /// since the backend reads a parameter outside it as unowned. The two
    /// values the call lends are dropped after it, the younger first. (A
    /// block lists the blocks its statements run; they are not statements.)
    #[test]
    fn a_local_read_at_its_last_access_moves_and_its_drop_goes() {
        let text = passes(
            |b| {
                let p = local(b, local_flags::PARAM);
                let x = local(b, 0);
                let s = call(b, 7, &[], Ty::STRING);
                b.set(x, s, NodeIdx::from_raw(1));
                let r1 = b.get(
                    x,
                    crate::ir::ReadMode::Copy,
                    Ty::STRING,
                    NodeIdx::from_raw(1),
                );
                call(b, 9, &[r1], Ty::VOID);
                let r2 = b.get(
                    x,
                    crate::ir::ReadMode::Copy,
                    Ty::STRING,
                    NodeIdx::from_raw(1),
                );
                let r3 = b.get(
                    p,
                    crate::ir::ReadMode::Copy,
                    Ty::STRING,
                    NodeIdx::from_raw(1),
                );
                call(b, 8, &[r2, r3], Ty::VOID);
                None
            },
            Ty::VOID,
        );
        // Cx conservatively declares a suspending ABI: its parameter's
        // Cold/Entry contracts precede the unchanged read/move graph.
        assert_eq!(
            text,
            "%0 Retain\n%1 Retain\n%2 Call\n%3 Store [$1] %2\n%4 Read copy [$1]\n%5 Retain\n\
             %6 Call %4\n%7 Read move [$1]\n%8 Read move [$0]\n%9 Call %7 %8\n%10 Drop [%8]\n\
             %11 Drop [%7]\n%12 Block [%0 %1 %2 %3 %4 %5 %6 %7 %8 %9 %10 %11]\nexit 0 $0\n"
        );
    }

    /// The copy verifier finds each `copy` read of a type that is not
    /// `Copy`, whether every instance or only some copy one; a `move` and
    /// a copyable type's copy are fine.
    #[test]
    fn the_copy_verifier_finds_each_copy_of_a_non_copyable_value() {
        let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
        let blk = b.open_block();
        let n = NodeIdx::from_raw(1);
        for ty in [UNIQ, OPEN, Ty::STRING] {
            let x = b.local(ty, Symbol::from_raw(0), 0, n);
            let made = call(&mut b, 7, &[], ty);
            b.set(x, made, n);
            let first = b.get(x, crate::ir::ReadMode::Copy, ty, n);
            call(&mut b, 9, &[first], Ty::VOID);
            let second = b.get(x, crate::ir::ReadMode::Copy, ty, n);
            call(&mut b, 9, &[second], Ty::VOID);
        }
        let root = b.close_block(blk, None, Ty::VOID, n);
        let mut body = b.finish(root, &[]).expect("verifies");
        let mut scratch = OwnScratch::default();
        crate::own::test_cx::run(&mut body, &Cx, &mut scratch).expect("passes");
        let text = show(&body);
        let found: Vec<(String, Tri)> = scratch
            .uncopied()
            .iter()
            .map(|u| {
                (
                    text.lines().nth(u.inst as usize).unwrap_or("").to_owned(),
                    u.copies,
                )
            })
            .collect();
        assert_eq!(
            found,
            [
                ("%2 Read copy [$0]".to_owned(), Tri::No),
                ("%9 Read copy [$1]".to_owned(), Tri::Maybe)
            ],
            "{text}"
        );
        assert!(text.contains("%5 Read move [$0]"), "{text}");
    }

    /// A value made before a loop and consumed inside it: the consumer
    /// takes a copy made in the loop, and the value is dropped after the
    /// loop. A value made in the loop and still owned at a `break` is
    /// dropped before it; the code after the `break` runs on no path, so
    /// it drops nothing.
    #[test]
    fn a_consumer_in_a_loop_takes_a_copy_and_a_break_drops_what_it_leaves() {
        let text = passes(
            |b| {
                let s = call(b, 7, &[], Ty::STRING);
                let lp = b.open_loop();
                let body = b.open_block();
                call(b, 9, &[s], Ty::VOID);
                let t = call(b, 7, &[], Ty::STRING);
                let n = NodeIdx::from_raw(1);
                b.emit(Tag::Break, lp.0.raw(), NONE, Ty::NEVER, n);
                call(b, 8, &[t], Ty::VOID);
                let body = b.close_block(body, None, Ty::VOID, n);
                b.close_loop(lp, body, Ty::VOID, n);
                None
            },
            Ty::VOID,
        );
        assert_eq!(
            text,
            "%0 Call\n%1 Read copy [%0]\n%2 Retain\n%3 Call %1\n%4 Call\n%5 Drop [%4]\n\
             %6 Break\n%7 Call %4\n%8 Block [%1 %2 %3 %4 %5 %6 %7]\n%9 Loop\n\
             %10 Drop [%0]\n%11 Block [%0 %8 %9 %10]\n"
        );
    }

    /// Rule 2: a value lent once and then consumed gets a copy for its
    /// consumer and a drop after it; the copy is the value's last use and
    /// its drop follows, so the copy moves and the drop goes.
    #[test]
    fn a_copy_of_a_value_at_its_last_use_moves() {
        let text = passes(
            |b| {
                let s = call(b, 7, &[], Ty::STRING);
                call(b, 8, &[s], Ty::VOID);
                call(b, 9, &[s], Ty::VOID);
                None
            },
            Ty::VOID,
        );
        assert_eq!(
            text,
            "%0 Call\n%1 Call %0\n%2 Read move [%0]\n%3 Call %2\n%4 Block [%0 %1 %2 %3]\n"
        );
    }

    /// Liveness around a loop: a local stored before the loop and read in
    /// it is read again on the next round, so its read does not move, and
    /// since it is only lent and nothing in the loop writes the local, it
    /// borrows; a local stored again in every round before its read moves
    /// there.
    #[test]
    fn a_read_in_a_loop_moves_only_when_each_round_stores_first() {
        let text = passes(
            |b| {
                let n = NodeIdx::from_raw(1);
                let kept = local(b, 0);
                let fresh = local(b, 0);
                let s = call(b, 7, &[], Ty::STRING);
                b.set(kept, s, n);
                let lp = b.open_loop();
                let body = b.open_block();
                let r = b.get(kept, crate::ir::ReadMode::Copy, Ty::STRING, n);
                call(b, 8, &[r], Ty::VOID);
                let t = call(b, 7, &[], Ty::STRING);
                b.set(fresh, t, n);
                // A call between keeps the local (`values::forward`).
                call(b, 8, &[], Ty::VOID);
                let r = b.get(fresh, crate::ir::ReadMode::Copy, Ty::STRING, n);
                call(b, 9, &[r], Ty::VOID);
                let body = b.close_block(body, None, Ty::VOID, n);
                b.close_loop(lp, body, Ty::VOID, n);
                None
            },
            Ty::VOID,
        );
        assert!(text.contains("Read borrow [$0]"), "{text}");
        assert!(text.contains("Read move [$1]"), "{text}");
        assert!(!text.contains("Drop [$1]\n%"), "{text}");
    }

    /// Forwarding (`values::forward`): a local stored and then read once
    /// right after, in the same block, is the stored value itself, which
    /// its reader consumes: no local, no copy and no drop. Each store of
    /// a local stored again starts a new value. A call between the store
    /// and the read keeps the local.
    #[test]
    fn a_local_read_once_after_its_store_forwards_its_value() {
        /// [`Cx`] whose strings hold no reference.
        struct NoRefs;
        crate::own::test_cx::own_cx!(
            NoRefs,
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
                fn holds_ref(&self, _: Ty) -> bool {
                    false
                }
            }
        );
        let text = passes_in(
            &NoRefs,
            |b| {
                let n = NodeIdx::from_raw(1);
                let once = local(b, 0);
                let kept = local(b, 0);
                let s = call(b, 7, &[], Ty::STRING);
                b.set(once, s, n);
                let r = b.get(once, crate::ir::ReadMode::Copy, Ty::STRING, n);
                call(b, 9, &[r], Ty::VOID);
                // A store again starts a new value (step 7a).
                let s = call(b, 7, &[], Ty::STRING);
                b.set(once, s, n);
                let r = b.get(once, crate::ir::ReadMode::Copy, Ty::STRING, n);
                call(b, 9, &[r], Ty::VOID);
                let t = call(b, 7, &[], Ty::STRING);
                b.set(kept, t, n);
                call(b, 8, &[], Ty::VOID);
                let r = b.get(kept, crate::ir::ReadMode::Copy, Ty::STRING, n);
                call(b, 9, &[r], Ty::VOID);
                None
            },
            Ty::VOID,
        );
        assert!(
            text.starts_with("%0 Call\n%1 Call %0\n%2 Call\n%3 Call %2\n"),
            "{text}"
        );
        assert!(!text.contains("[$0]"), "{text}");
        assert!(text.contains("Store [$1]"), "{text}");
        assert!(text.contains("Read move [$1]"), "{text}");

        // No local has just one store/read pair, so the projection census
        // is absent. Repeated whole assignments still forward normally.
        let text = passes_in(
            &NoRefs,
            |b| {
                let n = NodeIdx::from_raw(1);
                let repeated = local(b, 0);
                for _ in 0..2 {
                    let s = call(b, 7, &[], Ty::STRING);
                    b.set(repeated, s, n);
                    let r = b.get(repeated, crate::ir::ReadMode::Copy, Ty::STRING, n);
                    call(b, 9, &[r], Ty::VOID);
                }
                None
            },
            Ty::VOID,
        );
        assert!(!text.contains("Store"), "{text}");
        assert!(!text.contains("Read"), "{text}");
    }

    /// The result of a body moves out as its root block's tail.
    #[test]
    fn a_tail_moves_into_its_block() {
        let text = passes(|b| Some(call(b, 7, &[], Ty::STRING)), Ty::STRING);
        assert_eq!(text, "%0 Call\n%1 Block [%0] -> %0\n");
    }

    /// Borrow: a local read that only lends, with no write of the local
    /// before its value's last use, borrows, and its drop goes. A read whose
    /// local a store replaces before its value's last use cannot borrow; as
    /// nothing reads the old value after it, it moves instead. Empty at the
    /// exit after its last read moves, the local leaves the exit set.
    #[test]
    fn a_lent_read_borrows_unless_its_place_is_written_in_its_span() {
        let n = NodeIdx::from_raw(1);
        let text = passes(
            |b| {
                let x = local(b, 0);
                let s = call(b, 7, &[], Ty::STRING);
                b.set(x, s, n);
                let r1 = b.get(x, crate::ir::ReadMode::Copy, Ty::STRING, n);
                call(b, 8, &[r1], Ty::VOID);
                let r2 = b.get(x, crate::ir::ReadMode::Copy, Ty::STRING, n);
                let t = call(b, 7, &[], Ty::STRING);
                b.set(x, t, n);
                call(b, 8, &[r2], Ty::VOID);
                let r3 = b.get(x, crate::ir::ReadMode::Copy, Ty::STRING, n);
                call(b, 9, &[r3], Ty::VOID);
                None
            },
            Ty::VOID,
        );
        assert_eq!(
            text,
            "%0 Call\n%1 Store [$0] %0\n%2 Read borrow [$0]\n%3 Call %2\n\
             %4 Read move [$0]\n%5 Call\n%6 Store [$0] %5\n%7 Call %4\n\
             %8 Drop [%4]\n%9 Read move [$0]\n%10 Call %9\n\
             %11 Block [%0 %1 %2 %3 %4 %5 %6 %7 %8 %9 %10]\n"
        );
    }

    /// Borrow's binding local: an element read stored into a local that is
    /// stored once and only lent borrows, so the local holds a borrowed
    /// value: its drop goes and it leaves the exit set. A read behind a
    /// reference that a call may write keeps its copy.
    #[test]
    fn a_binding_local_holds_a_borrow_and_a_call_ends_a_heap_borrow() {
        let n = NodeIdx::from_raw(1);
        let us = Ty::prim(hd_types::Prim::Usize);
        let text = passes(
            |b| {
                let list = b.local(us, Symbol::from_raw(0), 0, n);
                let item = local(b, 0);
                let l = call(b, 6, &[], us);
                b.set(list, l, n);
                let h = b.get(list, crate::ir::ReadMode::Copy, us, n);
                let word = b.place(&format!("[%{} .0]", h.0).parse().expect("place"));
                let e = b.emit(Tag::Read, word, ReadMode::Use as u32, Ty::STRING, n);
                b.set(item, e, n);
                let r = b.get(item, crate::ir::ReadMode::Copy, Ty::STRING, n);
                call(b, 8, &[r], Ty::VOID);
                let o = call(b, 6, &[], us);
                let word = b.place(&format!("[*%{} .0]", o.0).parse().expect("place"));
                let f = b.emit(Tag::Read, word, ReadMode::Use as u32, Ty::STRING, n);
                call(b, 8, &[f], Ty::VOID);
                None
            },
            Ty::VOID,
        );
        assert!(text.contains("Read borrow [%2 .0]"), "{text}");
        assert!(text.contains("Read borrow [$1]"), "{text}");
        assert!(text.contains("Read copy [*%"), "{text}");
        assert!(!text.contains("Drop [$1]"), "{text}");
        assert!(!text.contains("exit 0 $1"), "{text}");
    }

    /// A non-copyable temporary needs moves even without a runtime drop:
    /// whole reads and payload projections must not become copies.
    #[test]
    fn uncounted_noncopyable_temporaries_move_whole_and_projected() {
        let n = NodeIdx::from_raw(1);
        let text = passes(
            |b| {
                let source = call(b, 7, &[], UNCOUNTED);
                let word = b.place(&format!("[%{} as .1 .0]", source.0).parse().expect("place"));
                let part = b.emit(Tag::Read, word, ReadMode::Use as u32, UNCOUNTED, n);
                call(b, 9, &[part], Ty::VOID);
                let source = call(b, 7, &[], UNCOUNTED);
                let word = b.place(&format!("[%{}]", source.0).parse().expect("place"));
                let whole = b.emit(Tag::Read, word, ReadMode::Use as u32, UNCOUNTED, n);
                call(b, 9, &[whole], Ty::VOID);
                None
            },
            Ty::VOID,
        );
        assert!(text.contains("Read move [%0 as .1 .0]"), "{text}");
        assert!(text.contains("Read move [%3]"), "{text}");
        assert!(!text.contains("Read copy"), "{text}");
        assert!(!text.contains("Drop"), "{text}");
    }

    /// Pair cancellation: a part read of a temporary that is read again
    /// later copies under move's per-base liveness; with nothing touching
    /// that part before the base's drop, the copy moves. The test facts
    /// lay no type out in place, so the drop stays whole and releases what
    /// the moves left.
    #[test]
    fn a_part_copy_before_the_drop_of_its_base_moves() {
        let n = NodeIdx::from_raw(1);
        let text = passes(
            |b| {
                let s = call(b, 7, &[], Ty::STRING);
                for k in 0..2 {
                    let word = b.place(&format!("[%{} .{k}]", s.0).parse().expect("place"));
                    let part = b.emit(Tag::Read, word, ReadMode::Use as u32, Ty::STRING, n);
                    call(b, 9, &[part], Ty::VOID);
                }
                None
            },
            Ty::VOID,
        );
        assert_eq!(
            text,
            "%0 Call\n%1 Read move [%0 .0]\n%2 Call %1\n%3 Read move [%0 .1]\n%4 Drop [%0]\n\
             %5 Call %3\n%6 Block [%0 %1 %2 %3 %4 %5]\n"
        );
    }

    /// References block a partial move only while their uses still reach
    /// the field. A deliberately live overlap must remain a copy.
    #[test]
    fn field_moves_wait_for_overlapping_reference_uses() {
        for live in [false, true] {
            let n = NodeIdx::from_raw(1);
            let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
            let block = b.open_block();
            let owner = b.local(OPEN, Symbol::from_raw(0), 0, n);
            let value = call(&mut b, 7, &[], OPEN);
            b.set(owner, value, n);
            let whole = b.place(&"[$0]".parse().expect("place"));
            let reference = b.emit(Tag::Ref, whole, crate::ir::ref_word::LOCAL, Ty::I32, n);
            if !live {
                call(&mut b, 8, &[reference], Ty::VOID);
            }
            let at = b.place(&"[$0 .0]".parse().expect("place"));
            let field = b.emit(Tag::Read, at, ReadMode::Use as u32, UNIQ, n);
            call(&mut b, 9, &[field], Ty::VOID);
            if live {
                call(&mut b, 8, &[reference], Ty::VOID);
            }
            let root = b.close_block(block, None, Ty::VOID, n);
            let mut body = b.finish(root, &[]).expect("verifies");
            crate::own::test_cx::run(&mut body, &Cx, &mut OwnScratch::default()).expect("passes");
            let i = (0..body.len())
                .find(|&i| body.tags[i] == Tag::Read && body.ty[i] == UNIQ)
                .expect("field read");
            assert_eq!(
                body.data[i][1],
                if live { ReadMode::Copy } else { ReadMode::Move } as u32,
                "{}",
                show(&body)
            );
        }
    }

    #[test]
    fn field_reference_liveness_has_no_machine_word_field_limit() {
        let n = NodeIdx::from_raw(1);
        let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
        let block = b.open_block();
        let owner = b.local(OPEN, Symbol::from_raw(0), 0, n);
        let value = call(&mut b, 7, &[], OPEN);
        b.set(owner, value, n);
        let whole = b.place(&"[$0]".parse().expect("place"));
        let reference = b.emit(Tag::Ref, whole, crate::ir::ref_word::LOCAL, Ty::I32, n);
        call(&mut b, 8, &[reference], Ty::VOID);
        for field in 0..66 {
            let at = b.place(&format!("[$0 .{field}]").parse().expect("place"));
            let value = b.emit(Tag::Read, at, ReadMode::Use as u32, UNIQ, n);
            call(&mut b, 9, &[value], Ty::VOID);
        }
        let root = b.close_block(block, None, Ty::VOID, n);
        let mut body = b.finish(root, &[]).expect("verifies");
        let mut scratch = OwnScratch::default();
        crate::own::test_cx::run(&mut body, &Cx, &mut scratch).expect("passes");
        assert!(scratch.uncopied().is_empty(), "{}", show(&body));
        assert_eq!(
            (0..body.len())
                .filter(|&i| body.tags[i] == Tag::Read
                    && body.ty[i] == UNIQ
                    && body.data[i][1] == ReadMode::Move as u32)
                .count(),
            66
        );
    }

    /// Exclusive mode (#1118): a read through a `&T` parameter borrows across
    /// a call that may write, unless the call receives that reference.
    fn exclusive_passes(mut body: Body, excl: bool) -> (String, u64, Body) {
        use crate::ir::sub_flags::EXCLUSIVE;
        if excl {
            body.sub_flags[0] |= EXCLUSIVE;
        }
        let mut scratch = OwnScratch::default();
        crate::own::test_cx::run(&mut body, &Cx, &mut scratch).expect("passes");
        let errs = verify_owned(&body, &Cx);
        assert!(errs.is_empty(), "{errs:?}\n{}", show(&body));
        (show(&body), scratch.relies(), body)
    }

    #[test]
    fn exclusive_mode_borrows_through_a_reference_parameter_across_a_call() {
        use crate::ir::sub_flags::EXCLUSIVE;
        let n = NodeIdx::from_raw(1);
        let build = |receive: bool| {
            let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
            let blk = b.open_block();
            let p = local(&mut b, local_flags::PARAM);
            let word = b.place(&"[*$0 .0]".parse().expect("place"));
            let r = b.emit(Tag::Read, word, ReadMode::Use as u32, Ty::STRING, n);
            let args = if receive {
                vec![b.get(p, crate::ir::ReadMode::Copy, Ty::STRING, n)]
            } else {
                vec![]
            };
            call(&mut b, 8, &args, Ty::VOID);
            call(&mut b, 8, &[r], Ty::VOID);
            // Keeps the owned parameter, and so its referent, past the span.
            let whole = b.get(p, crate::ir::ReadMode::Copy, Ty::STRING, n);
            call(&mut b, 8, &[whole], Ty::VOID);
            let root = b.close_block(blk, None, Ty::VOID, n);
            b.finish(root, &[]).expect("verifies")
        };
        let (text, relies, _) = exclusive_passes(build(false), false);
        assert!(text.contains("Read copy [*$0 .0]") && relies == 0, "{text}");
        let (text, relies, _) = exclusive_passes(build(true), true);
        assert!(text.contains("Read copy [*$0 .0]") && relies == 0, "{text}");
        let (text, relies, mut body) = exclusive_passes(build(false), true);
        assert!(
            text.contains("Read borrow [*$0 .0]") && relies == 1,
            "{text}"
        );
        body.sub_flags[0] &= !EXCLUSIVE;
        assert!(!verify_owned(&body, &Cx).is_empty(), "{text}");
    }

    #[test]
    fn exclusive_copy_prices_only_conditional_exit_savings() -> Result<(), String> {
        struct Probe;
        crate::own::test_cx::own_cx!(
            Probe,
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
                fn summarizes(&self) -> bool {
                    true
                }
                fn local_ref_param(&self, _: DefId, _: usize, _: usize) -> bool {
                    true
                }
            }
        );
        let n = NodeIdx::from_raw(1);
        // The same pair on a conditional exit, or on the normal path.
        for (padding, early, exclusive, expected) in [
            (0, true, false, 1),
            (300, true, false, 0),
            (300, false, false, 1),
            (300, true, true, 1),
        ] {
            let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
            let root = b.open_block();
            let p = local(&mut b, local_flags::PARAM);
            for _ in 0..padding {
                call(&mut b, 8, &[], Ty::VOID);
            }
            let cond = call(&mut b, 6, &[], Ty::BOOL);
            let arm = b.open_block();
            let word = b.place(&"[*$0 .0]".parse().map_err(|e| format!("{e:?}"))?);
            let read = b.emit(Tag::Read, word, ReadMode::Use as u32, Ty::STRING, n);
            call(&mut b, 8, &[], Ty::VOID);
            call(&mut b, 8, &[read], Ty::VOID);
            if early {
                b.emit(Tag::Return, NONE, NONE, Ty::NEVER, n);
            }
            let yes = b.close_block(arm, None, Ty::VOID, n);
            let no = b.open_block();
            let no = b.close_block(no, None, Ty::VOID, n);
            let arms = b.refs_record(&[yes, no]);
            b.emit(Tag::If, cond.0, arms, Ty::VOID, n);
            let whole = b.get(p, ReadMode::Copy, Ty::STRING, n);
            call(&mut b, 8, &[whole], Ty::VOID);
            let root = b.close_block(root, None, Ty::VOID, n);
            let mut body = b.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
            if exclusive {
                body.sub_flags[0] |= crate::ir::sub_flags::EXCLUSIVE;
            }
            let mut scratch = OwnScratch::default();
            crate::own::test_cx::run(&mut body, &Probe, &mut scratch)?;
            assert_eq!(scratch.relies(), expected, "{padding} {early} {exclusive}");
        }
        Ok(())
    }

    /// Exclusive mode (#2943): a read through one `&T` parameter borrows
    /// across a store through another parameter's reference, which the
    /// caller's loans keep apart, but not across a store through its own.
    #[test]
    fn exclusive_mode_borrows_across_a_store_through_another_reference_parameter() {
        use crate::ir::sub_flags::EXCLUSIVE;
        let n = NodeIdx::from_raw(1);
        let build = |target: &str| {
            let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
            let blk = b.open_block();
            let p = local(&mut b, local_flags::PARAM);
            local(&mut b, local_flags::PARAM);
            let word = b.place(&"[*$0 .0]".parse().expect("place"));
            let r = b.emit(Tag::Read, word, ReadMode::Use as u32, Ty::STRING, n);
            let v = call(&mut b, 7, &[], Ty::STRING);
            let word = b.place(&target.parse().expect("place"));
            b.emit(Tag::Store, word, v.0, Ty::VOID, n);
            call(&mut b, 8, &[r], Ty::VOID);
            // Keeps the owned parameter, and so its referent, past the span.
            let whole = b.get(p, crate::ir::ReadMode::Copy, Ty::STRING, n);
            call(&mut b, 8, &[whole], Ty::VOID);
            let root = b.close_block(blk, None, Ty::VOID, n);
            b.finish(root, &[]).expect("verifies")
        };
        let (text, relies, _) = exclusive_passes(build("[*$1 .0]"), false);
        assert!(text.contains("Read copy [*$0 .0]") && relies == 0, "{text}");
        let (text, relies, _) = exclusive_passes(build("[*$0 .0]"), true);
        assert!(text.contains("Read copy [*$0 .0]") && relies == 0, "{text}");
        let (text, relies, mut body) = exclusive_passes(build("[*$1 .0]"), true);
        assert!(
            text.contains("Read borrow [*$0 .0]") && relies == 1,
            "{text}"
        );
        body.sub_flags[0] &= !EXCLUSIVE;
        assert!(!verify_owned(&body, &Cx).is_empty(), "{text}");
    }

    /// Exclusive mode: a coercion that keeps its value (`&mut T` weakened
    /// to `&T`, as an inlined `&self` reader's argument) is the reference
    /// it coerces. Read through, it leaves the parameter exclusive, so a
    /// read through another parameter still borrows across a store
    /// through this one; stored in a local, it does not.
    #[test]
    fn a_weakened_reference_read_through_keeps_its_parameter_exclusive() {
        use crate::ir::sub_flags::EXCLUSIVE;
        let n = NodeIdx::from_raw(1);
        let build = |stored: bool| {
            let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
            let blk = b.open_block();
            let p = local(&mut b, local_flags::PARAM);
            let q = local(&mut b, local_flags::PARAM);
            let keep = local(&mut b, 0);
            let word = b.place(&"[*$0 .0]".parse().expect("place"));
            let r = b.emit(Tag::Read, word, ReadMode::Use as u32, Ty::STRING, n);
            let whole = b.get(q, crate::ir::ReadMode::Copy, Ty::STRING, n);
            let weak = b.coerce(crate::ir::Coercion::Weaken, 0, whole, Ty::STRING, n);
            if stored {
                b.set(keep, weak, n);
            } else {
                let word = b.place(&format!("[*%{} .1]", weak.0).parse().expect("place"));
                let f = b.emit(Tag::Read, word, ReadMode::Use as u32, Ty::STRING, n);
                call(&mut b, 8, &[f], Ty::VOID);
            }
            let v = call(&mut b, 7, &[], Ty::STRING);
            let word = b.place(&"[*$1 .0]".parse().expect("place"));
            b.emit(Tag::Store, word, v.0, Ty::VOID, n);
            call(&mut b, 8, &[r], Ty::VOID);
            // Keeps the owned parameter, and so its referent, past the span.
            let whole = b.get(p, crate::ir::ReadMode::Copy, Ty::STRING, n);
            call(&mut b, 8, &[whole], Ty::VOID);
            let root = b.close_block(blk, None, Ty::VOID, n);
            b.finish(root, &[]).expect("verifies")
        };
        let passes = |mut body: Body| {
            body.sub_flags[0] |= EXCLUSIVE;
            let mut scratch = OwnScratch::default();
            crate::own::test_cx::run(&mut body, &Cx, &mut scratch).expect("passes");
            let errs = verify_owned(&body, &Cx);
            assert!(errs.is_empty(), "{errs:?}\n{}", show(&body));
            (show(&body), scratch.relies())
        };
        let (text, relies) = passes(build(false));
        assert!(
            text.contains("Read borrow [*$0 .0]") && relies == 1,
            "{text}"
        );
        let (text, relies) = passes(build(true));
        assert!(text.contains("Read copy [*$0 .0]") && relies == 0, "{text}");
    }

    /// The verifier rejects a borrow whose place a store replaces while the
    /// borrowed value lives.
    #[test]
    fn the_verifier_rejects_a_borrow_across_a_store_of_its_place() {
        let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
        let blk = b.open_block();
        let n = NodeIdx::from_raw(1);
        let x = local(&mut b, 0);
        let s = call(&mut b, 7, &[], Ty::STRING);
        b.set(x, s, n);
        let r = b.emit(
            Tag::Read,
            x.raw() | crate::ir::place::BARE_LOCAL,
            ReadMode::Borrow as u32,
            Ty::STRING,
            n,
        );
        let t = call(&mut b, 7, &[], Ty::STRING);
        b.emit(
            Tag::Store,
            x.raw() | crate::ir::place::BARE_LOCAL,
            t.0,
            Ty::VOID,
            n,
        );
        call(&mut b, 8, &[r], Ty::VOID);
        b.emit(
            Tag::Drop,
            x.raw() | crate::ir::place::BARE_LOCAL,
            NONE,
            Ty::VOID,
            n,
        );
        let root = b.close_block(blk, None, Ty::VOID, n);
        let mut body = b.finish_tolerating(root, &[], &[22]).expect("valid");
        body.exit_drops.push((hd_base::SubId::from_raw(0), x));
        assert!(
            verify_owned(&body, &Cx)
                .iter()
                .any(|e| e.what.contains("lives across `Store`")),
            "{:?}",
            verify_owned(&body, &Cx)
        );
    }

    /// A part taken by a move read lets more parts or a drop of the rest
    /// follow, and nothing else: the verifier accepts a drop of the whole
    /// after it, and rejects a use.
    #[test]
    fn the_verifier_lets_only_the_rest_follow_a_part_move() {
        let build = |use_after: bool| {
            let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
            let blk = b.open_block();
            let s = call(&mut b, 7, &[], Ty::STRING);
            let n = NodeIdx::from_raw(1);
            let word = b.place(&format!("[%{} .0]", s.0).parse().expect("place"));
            let part = b.emit(Tag::Read, word, ReadMode::Move as u32, Ty::STRING, n);
            call(&mut b, 9, &[part], Ty::VOID);
            if use_after {
                call(&mut b, 8, &[s], Ty::VOID);
            }
            let word = b.place(&format!("[%{}]", s.0).parse().expect("place"));
            b.emit(Tag::Drop, word, NONE, Ty::VOID, n);
            let root = b.close_block(blk, None, Ty::VOID, n);
            b.finish_tolerating(root, &[], &[22]).expect("valid")
        };
        assert!(verify_owned(&build(false), &Cx).is_empty());
        assert!(
            verify_owned(&build(true), &Cx)
                .iter()
                .any(|e| e.what.contains("after its consumer or its drop"))
        );
    }

    /// The verifier catches a value never dropped, one dropped twice and
    /// one read after its drop.
    #[test]
    fn the_verifier_rejects_leaks_double_drops_and_uses_after_a_drop() {
        let build = |f: &dyn Fn(&mut TirBuilder, crate::ir::Ref)| {
            let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
            let blk = b.open_block();
            let s = call(&mut b, 7, &[], Ty::STRING);
            f(&mut b, s);
            let root = b.close_block(blk, None, Ty::VOID, NodeIdx::from_raw(1));
            b.finish_tolerating(root, &[], &[22]).expect("valid")
        };
        let drop = |b: &mut TirBuilder, v: crate::ir::Ref| {
            let word = b.place(&format!("[%{}]", v.0).parse().expect("place"));
            b.emit(Tag::Drop, word, NONE, Ty::VOID, NodeIdx::from_raw(1));
        };
        let leak = build(&|_, _| {});
        assert!(
            verify_owned(&leak, &Cx)
                .iter()
                .any(|e| e.what.contains("still owned"))
        );
        let twice = build(&|b, s| {
            drop(b, s);
            drop(b, s);
        });
        assert!(
            verify_owned(&twice, &Cx)
                .iter()
                .any(|e| e.what.contains("twice"))
        );
        let after = build(&|b, s| {
            drop(b, s);
            call(b, 8, &[s], Ty::VOID);
        });
        assert!(
            verify_owned(&after, &Cx)
                .iter()
                .any(|e| e.what.contains("after its consumer or its drop"))
        );
    }

    /// A local moved on both arms needs no drop. A local moved on one
    /// arm drops at the end of the other. Neither needs an exit row.
    #[test]
    fn branch_drops_follow_the_arm_that_keeps_the_value() {
        let n = NodeIdx::from_raw(1);
        let text = passes(
            |b| {
                let x = local(b, 0);
                let y = local(b, 0);
                let s = call(b, 7, &[], Ty::STRING);
                b.set(x, s, n);
                let t = call(b, 7, &[], Ty::STRING);
                b.set(y, t, n);
                let c = call(b, 6, &[], Ty::BOOL);
                let then = b.open_block();
                let r = b.get(x, crate::ir::ReadMode::Copy, Ty::STRING, n);
                call(b, 9, &[r], Ty::VOID);
                let r = b.get(y, crate::ir::ReadMode::Copy, Ty::STRING, n);
                call(b, 9, &[r], Ty::VOID);
                let then = b.close_block(then, None, Ty::VOID, n);
                let els = b.open_block();
                let r = b.get(x, crate::ir::ReadMode::Copy, Ty::STRING, n);
                call(b, 9, &[r], Ty::VOID);
                let els = b.close_block(els, None, Ty::VOID, n);
                let arms = b.refs_record(&[then, els]);
                b.emit(Tag::If, c.0, arms, Ty::VOID, n);
                None
            },
            Ty::VOID,
        );
        assert_eq!(
            text,
            "%0 Call\n%1 Store [$0] %0\n%2 Call\n%3 Store [$1] %2\n%4 Call\n\
             %5 Read move [$0]\n%6 Call %5\n%7 Read move [$1]\n%8 Call %7\n\
             %9 Block [%5 %6 %7 %8]\n%10 Read move [$0]\n%11 Call %10\n\
             %12 Drop [$1]\n%13 Block [%10 %11 %12]\n%14 If %4\n\
             %15 Block [%0 %1 %2 %3 %4 %9 %13 %14]\n"
        );
    }

    /// A hooked local moved on one arm only (#2306): its drop after the
    /// arms runs under its drop flag once elaborated, and the verifier
    /// reads the flag's `If` as the drop on both ways out, as a stored
    /// body is checked. Without the drop the local still leaks.
    #[test]
    fn an_elaborated_flag_guarded_drop_empties_its_local() {
        let n = NodeIdx::from_raw(1);
        let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
        let blk = b.open_block();
        let x = b.local(HOOKED, Symbol::from_raw(0), 0, n);
        let v = call(&mut b, 7, &[], HOOKED);
        b.set(x, v, n);
        // Read by address, as `bytes.capacity()`: a slot, whose drop
        // reads a flag.
        let whole = b.place(&"[$0]".parse().expect("place"));
        let reference = b.emit(Tag::Ref, whole, crate::ir::ref_word::LOCAL, Ty::I32, n);
        call(&mut b, 8, &[reference], Ty::VOID);
        let c = call(&mut b, 6, &[], Ty::BOOL);
        let then = b.open_block();
        let then = b.close_block(then, None, Ty::VOID, n);
        let els = b.open_block();
        let r = b.get(x, crate::ir::ReadMode::Copy, HOOKED, n);
        call(&mut b, 9, &[r], Ty::VOID);
        let els = b.close_block(els, None, Ty::VOID, n);
        let arms = b.refs_record(&[then, els]);
        b.emit(Tag::If, c.0, arms, Ty::VOID, n);
        let root = b.close_block(blk, None, Ty::VOID, n);
        let mut body = b.finish(root, &[]).expect("verifies");
        crate::own::test_cx::run(&mut body, &Cx, &mut OwnScratch::default()).expect("passes");
        super::elaborate(&mut body, &Cx).expect("elaborates");
        let leaks = |b: &Body| {
            let errs = verify_owned(b, &Cx);
            errs.iter().any(|e| e.invariant == 23)
        };
        assert!(
            !leaks(&body),
            "{:?}\n{}",
            verify_owned(&body, &Cx),
            show(&body)
        );
        let bare = crate::ir::place::BARE_LOCAL | x.raw();
        let guarded = (0..body.len())
            .find(|&i| body.tags[i] == Tag::Drop && body.data[i][0] == bare)
            .map(crate::ir::u32_of)
            .expect("the flag's drop");
        let blk = (0..body.len())
            .find(|&i| {
                body.tags[i] == Tag::Block && body.record(body.data[i][0]).contains(&guarded)
            })
            .expect("its block");
        let rest: Vec<u32> = (body.record(body.data[blk][0]).iter())
            .copied()
            .filter(|&m| m != guarded)
            .collect();
        body.data[blk][0] = body.push_record(&rest);
        assert!(leaks(&body), "{}", show(&body));
    }

    /// Known-null in a loop: a local stored and moved on each round is
    /// empty at the loop's head and after it, so the drop after the loop
    /// and its exit row go.
    #[test]
    fn a_drop_after_a_loop_that_moves_each_round_goes() {
        let n = NodeIdx::from_raw(1);
        let text = passes(
            |b| {
                let x = local(b, 0);
                let s = call(b, 7, &[], Ty::STRING);
                b.set(x, s, n);
                let lp = b.open_loop();
                let body = b.open_block();
                let r = b.get(x, crate::ir::ReadMode::Copy, Ty::STRING, n);
                call(b, 9, &[r], Ty::VOID);
                let c = call(b, 6, &[], Ty::BOOL);
                let then = b.open_block();
                b.emit(Tag::Break, lp.0.raw(), NONE, Ty::NEVER, n);
                let then = b.close_block(then, None, Ty::NEVER, n);
                let arms = b.refs_record(&[then]);
                b.emit(Tag::If, c.0, arms, Ty::VOID, n);
                let t = call(b, 7, &[], Ty::STRING);
                b.set(x, t, n);
                let body = b.close_block(body, None, Ty::VOID, n);
                b.close_loop(lp, body, Ty::VOID, n);
                None
            },
            Ty::VOID,
        );
        assert!(!text.contains("Drop [$0]"), "{text}");
        assert!(!text.contains("exit 0 $0"), "{text}");
    }

    /// Drop flags (#1420): `n` hooked locals, each moved on one branch,
    /// and one moved nowhere. Each moved local gets one flag local, set
    /// at its store, cleared at its move and after its drop, which its
    /// exit row repeats; the unmoved one, dropped once, gets none. The
    /// statements grow linearly with `n`.
    fn flagged_branches(n: usize) -> Body {
        let at = NodeIdx::from_raw(1);
        let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
        let blk = b.open_block();
        let still = b.local(HOOKED, Symbol::from_raw(0), 0, at);
        let s = call(&mut b, 7, &[], HOOKED);
        b.set(still, s, at);
        for _ in 0..n {
            let x = b.local(HOOKED, Symbol::from_raw(0), 0, at);
            let s = call(&mut b, 7, &[], HOOKED);
            b.set(x, s, at);
            let c = call(&mut b, 6, &[], Ty::BOOL);
            let then = b.open_block();
            let r = b.get(x, crate::ir::ReadMode::Copy, HOOKED, at);
            call(&mut b, 9, &[r], Ty::VOID);
            let then = b.close_block(then, None, Ty::VOID, at);
            let arms = b.refs_record(&[then]);
            b.emit(Tag::If, c.0, arms, Ty::VOID, at);
        }
        let root = b.close_block(blk, None, Ty::VOID, at);
        let mut body = b.finish(root, &[]).expect("verifies");
        crate::own::test_cx::run(&mut body, &Cx, &mut OwnScratch::default()).expect("passes");
        let errs = verify_owned(&body, &Cx);
        assert!(errs.is_empty(), "{errs:?}\n{}", show(&body));
        body
    }

    #[test]
    fn a_hooked_local_moved_on_one_branch_has_a_flag_local() {
        let body = flagged_branches(1);
        let flags: Vec<_> = (0..body.len())
            .filter(|&i| matches!(body.tags[i], Tag::FlagSet | Tag::FlagClear))
            .map(|i| {
                (
                    body.tags[i],
                    body.view(body.data[i][0]).local(),
                    body.data[i][1],
                )
            })
            .collect();
        // `$1` moves; its flag is `$2`, a `bool` local the pass made.
        assert_eq!(
            flags,
            [
                (Tag::FlagSet, Some(1), 2),
                (Tag::FlagClear, Some(1), 2),
                (Tag::FlagClear, Some(1), 2),
            ],
            "{}",
            show(&body)
        );
        assert_eq!(body.local_ty[2], Ty::BOOL);
        assert_eq!(body.local_ty.len(), 3);
    }

    /// Drop flags (#1420): a call lent `n` counted temporaries, whose `n`
    /// drops follow it, then a hooked local's move.
    fn flagged_after_counts(n: usize) -> Body {
        let at = NodeIdx::from_raw(1);
        let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
        let blk = b.open_block();
        let x = b.local(HOOKED, Symbol::from_raw(0), 0, at);
        let s = call(&mut b, 7, &[], HOOKED);
        b.set(x, s, at);
        let strings: Vec<_> = (0..n).map(|_| call(&mut b, 7, &[], Ty::STRING)).collect();
        call(&mut b, 8, &strings, Ty::VOID);
        let r = b.get(x, crate::ir::ReadMode::Copy, HOOKED, at);
        call(&mut b, 9, &[r], Ty::VOID);
        let root = b.close_block(blk, None, Ty::VOID, at);
        b.finish(root, &[]).expect("verifies")
    }

    /// Unlike the conditional move above, this move leaves the local
    /// empty on every exit. No flag local or flag writes should survive.
    #[test]
    fn a_hooked_local_moved_unconditionally_needs_no_flag() -> Result<(), String> {
        let mut b = flagged_after_counts(0);
        crate::own::test_cx::run(&mut b, &Cx, &mut OwnScratch::default())?;
        let names_local = |i: usize| b.view(b.data[i][0]).local() == Some(0);
        assert!(
            (0..b.len()).any(|i| b.tags[i] == Tag::Read
                && b.data[i][1] == crate::ir::ReadMode::Move as u32
                && names_local(i)),
            "{}",
            show(&b)
        );
        assert!(
            !(0..b.len()).any(
                |i| matches!(b.tags[i], Tag::FlagSet | Tag::FlagClear | Tag::Drop)
                    && names_local(i)
            ),
            "{}",
            show(&b)
        );
        Ok(())
    }

    #[test]
    fn the_flag_pass_works_linearly_past_a_run_of_drops() {
        let work = |n| {
            let mut body = flagged_after_counts(n);
            let ((), work) = crate::ir::flow::work::measure(|| {
                crate::own::test_cx::run(&mut body, &Cx, &mut OwnScratch::default())
                    .expect("passes");
            });
            work
        };
        let (small, large) = (work(3), work(30));
        assert!(large <= 10 * small + 10, "{small} -> {large}");
    }

    #[test]
    fn drop_flag_statements_grow_linearly_with_the_moves() {
        let count = |n| {
            let b = flagged_branches(n);
            (0..b.len())
                .filter(|&i| matches!(b.tags[i], Tag::FlagSet | Tag::FlagClear))
                .count()
        };
        assert_eq!(count(10), 3 * 10);
        assert_eq!(count(100), 3 * 100);
    }

    /// Known-null at a suspension point: its cancel exit releases the
    /// values that may hold a count there, a lent argument and a value consumed
    /// after it, and a local that may hold a value there keeps its exit
    /// row although it is empty at the exit itself; a local moved before
    /// it leaves the exit set.
    #[test]
    fn a_suspension_point_unwinds_what_it_holds() {
        let n = NodeIdx::from_raw(1);
        let text = passes(
            |b| {
                let x = local(b, 0);
                let y = local(b, 0);
                let s = call(b, 7, &[], Ty::STRING);
                b.set(x, s, n);
                let r = b.get(x, crate::ir::ReadMode::Copy, Ty::STRING, n);
                call(b, 9, &[r], Ty::VOID);
                let s = call(b, 7, &[], Ty::STRING);
                b.set(y, s, n);
                let a = call(b, 7, &[], Ty::STRING);
                let t = call(b, 7, &[], Ty::STRING);
                let aw = call(b, 8, &[a], Ty::VOID);
                b.body_mut().tags[aw.0 as usize] = Tag::Await;
                call(b, 9, &[t], Ty::VOID);
                let r = b.get(y, crate::ir::ReadMode::Copy, Ty::STRING, n);
                call(b, 9, &[r], Ty::VOID);
                None
            },
            Ty::VOID,
        );
        assert!(text.contains("exit 0 $1\n"), "{text}");
        assert!(!text.contains("exit 0 $0"), "{text}");
        // The cancel exit releases what the point holds, then leaves.
        assert!(
            text.contains("%16 Release\n%17 Release\n%18 Return\n%19 Block [%16 %17 %18]\n"),
            "{text}"
        );
        assert!(
            text.contains("cancel %9 releases %7\ncancel %9 releases %8\n"),
            "{text}"
        );
    }

    /// Each suspension point owns its cancel block, which releases what
    /// the point holds; the owned verifier rejects a cancel row out of
    /// order, one that names no block, and a point whose block lacks a
    /// value it holds.
    #[test]
    fn a_cancel_block_belongs_to_its_point() {
        let n = NodeIdx::from_raw(1);
        let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
        let blk = b.open_block();
        let t = call(&mut b, 7, &[], Ty::STRING);
        for _ in 0..2 {
            let aw = call(&mut b, 8, &[], Ty::VOID);
            b.body_mut().tags[aw.0 as usize] = Tag::Await;
        }
        call(&mut b, 9, &[t], Ty::VOID);
        let root = b.close_block(blk, None, Ty::VOID, n);
        let mut body = b.finish(root, &[]).expect("verifies");
        crate::own::test_cx::run(&mut body, &Cx, &mut OwnScratch::default()).expect("passes");
        let errs = |b: &Body| -> Vec<String> {
            verify_owned(b, &Cx).into_iter().map(|e| e.what).collect()
        };
        assert_eq!(errs(&body), Vec::<String>::new());
        let topo = crate::ir::Topology::new(&body);
        assert_eq!(body.cancel.len(), 2);
        for &(at, blk) in &body.cancel {
            assert_eq!(topo.owner[blk as usize], at);
            assert_eq!(topo.sub[blk as usize], 0);
        }
        let held: Vec<u32> = body.cancel_releases().map(|r| r.1).collect();
        // The renumbered `t`, held at both points.
        assert!(held.len() == 2 && held[0] == held[1], "{held:?}");
        assert_eq!(body.tags[held[0] as usize], Tag::Call);
        let has = |b: &Body, what: &str| errs(b).iter().any(|e| e.contains(what));
        let mut bad = body.clone();
        bad.cancel.swap(0, 1);
        assert!(
            has(&bad, "cancel row 1 is out of order"),
            "{:?}",
            errs(&bad)
        );
        let mut bad = body.clone();
        bad.cancel[0].1 = u32::MAX - 1;
        assert!(has(&bad, "which is no point's block"));
        let mut bad = body.clone();
        bad.cancel.remove(0);
        assert!(has(&bad, "whose cancel block lacks it"), "{:?}", errs(&bad));
    }

    /// Move's rule 4: a `Ref` of a celled local at its last access takes
    /// the local's count, but not in a sub-body that holds a suspension
    /// point, whose frame saves the cell's local at each point: there the
    /// reference counts and the local keeps its drop.
    #[test]
    fn a_reference_takes_its_cell_only_outside_a_suspending_body() {
        let n = NodeIdx::from_raw(1);
        let body = |suspend: bool| {
            passes(
                move |b| {
                    let x = local(b, 0);
                    let s = call(b, 7, &[], Ty::STRING);
                    b.set(x, s, n);
                    let word = b.place(&format!("[${}]", x.raw()).parse().expect("place"));
                    let r = b.emit(Tag::Ref, word, 0, Ty::STRING, n);
                    let c = call(b, 8, &[r], Ty::VOID);
                    if suspend {
                        b.body_mut().tags[c.0 as usize] = Tag::Await;
                    }
                    None
                },
                Ty::VOID,
            )
        };
        let plain = body(false);
        let suspending = body(true);
        assert!(plain.contains("Ref take [$0]"), "{plain}");
        assert!(!plain.contains("Drop [$0]"), "{plain}");
        assert!(!suspending.contains("take"), "{suspending}");
        assert!(suspending.contains("Drop [$0]"), "{suspending}");
    }

    /// A whole-value read after an earlier reference moves the payload out
    /// of the cell at its last access, so an uncounted owned value is
    /// transferred rather than copied and then dropped. The cell, a box
    /// whose life is not its value's, keeps its `Drop`.
    #[test]
    fn a_last_read_moves_out_of_a_cell() {
        let n = NodeIdx::from_raw(1);
        let text = passes(
            |b| {
                let x = local(b, 0);
                let s = call(b, 7, &[], Ty::STRING);
                b.set(x, s, n);
                let word = b.place(&format!("[${}]", x.raw()).parse().expect("place"));
                let r = b.emit(Tag::Ref, word, 0, Ty::STRING, n);
                call(b, 8, &[r], Ty::VOID);
                let moved = b.get(x, crate::ir::ReadMode::Copy, Ty::STRING, n);
                call(b, 9, &[moved], Ty::VOID);
                None
            },
            Ty::VOID,
        );
        assert!(!text.contains("Ref take [$0]"), "{text}");
        assert!(text.contains("Read move [$0]"), "{text}");
        assert!(text.contains("Drop [$0]"), "{text}");
    }

    /// A frame local (`frame`): a local reference to `$0` bound to `$1`
    /// keeps `$0` alive until the last read through `$1`, past the
    /// reference's own statement, and never takes its count. A reference
    /// that is not local (no `ref_word::LOCAL`) leaves `$0` in its cell,
    /// taken at its last access.
    #[test]
    fn a_frame_local_lives_until_the_last_read_through_its_reference() {
        let n = NodeIdx::from_raw(1);
        let body = |bits: u32| {
            passes(
                move |b| {
                    let x = local(b, 0);
                    let r = local(b, 0);
                    let s = call(b, 7, &[], Ty::STRING);
                    b.set(x, s, n);
                    let word = b.place(&format!("[${}]", x.raw()).parse().expect("place"));
                    let at = b.emit(Tag::Ref, word, bits, Ty::STRING, n);
                    b.set(r, at, n);
                    let through = b.place(&format!("[*${}]", r.raw()).parse().expect("place"));
                    let v = b.emit(Tag::Read, through, ReadMode::Use as u32, Ty::STRING, n);
                    call(b, 8, &[v], Ty::VOID);
                    None
                },
                Ty::VOID,
            )
        };
        let frame = body(crate::ir::ref_word::LOCAL);
        let x_drop = frame.find("Drop [$0]").expect("a drop of $0");
        assert!(frame.contains("Ref frame [$0]"), "{frame}");
        assert!(
            frame.find("Read copy [*$1]").expect("the read") < x_drop,
            "{frame}"
        );
        let counted = body(0);
        assert!(counted.contains("Ref take [$0]"), "{counted}");
    }

    /// A celled local stored first on one branch and again after it: its
    /// `Box` stands in the block holding every use, right before the `If`
    /// that holds the first store (`storage::boxes`), and needs no zero
    /// fill, since nothing leaves between them.
    #[test]
    fn a_cell_is_boxed_before_the_statement_holding_its_first_store() {
        let n = NodeIdx::from_raw(1);
        let text = passes(
            |b| {
                let x = local(b, 0);
                let c = call(b, 6, &[], Ty::BOOL);
                let then = b.open_block();
                let s = call(b, 7, &[], Ty::STRING);
                b.set(x, s, n);
                let then = b.close_block(then, None, Ty::VOID, n);
                let arms = b.refs_record(&[then]);
                b.emit(Tag::If, c.0, arms, Ty::VOID, n);
                let s = call(b, 7, &[], Ty::STRING);
                b.set(x, s, n);
                let word = b.place(&format!("[${}]", x.raw()).parse().expect("place"));
                let r = b.emit(Tag::Ref, word, 0, Ty::STRING, n);
                call(b, 8, &[r], Ty::VOID);
                None
            },
            Ty::VOID,
        );
        let id = |tag: &str| {
            let line = text
                .lines()
                .find(|l| l.ends_with(tag) || l.contains(&format!(" {tag} ")));
            line.and_then(|l| l.split(' ').next())
                .expect("the statement")
        };
        let (boxed, branch) = (id("Box"), id("If"));
        let root = text
            .lines()
            .rfind(|l| l.contains(" Block ["))
            .expect("the root");
        assert!(root.contains(&format!("{boxed} {branch}")), "{text}");
        assert!(!text.contains("full "), "{text}");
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

    /// A body of two string parameters built by `f`, its returned
    /// parameter, and its summary after the passes.
    fn summarized(
        f: impl FnOnce(&mut TirBuilder, LocalId, LocalId) -> Option<crate::ir::Ref>,
        ty: Ty,
    ) -> (Option<u8>, Option<super::Summary>) {
        let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
        let blk = b.open_block();
        let p0 = local(&mut b, local_flags::PARAM);
        let p1 = local(&mut b, local_flags::PARAM);
        let tail = f(&mut b, p0, p1);
        let root = b.close_block(blk, tail, ty, NodeIdx::from_raw(1));
        let mut body = b.finish(root, &[]).expect("verifies");
        let returns = super::returned_param(&body);
        let mut scratch = OwnScratch::default();
        crate::own::test_cx::run(&mut body, &Flat, &mut scratch).expect("passes");
        (returns, super::summary(&body, &Flat, &scratch, returns))
    }

    /// A parameter that holds a `Drop` value is kept, though the body only
    /// lends it: its hooks run at the callee's exit in every pipeline.
    #[test]
    fn a_summary_keeps_a_parameter_that_holds_a_drop_value() {
        struct Dropping;
        crate::own::test_cx::own_cx!(Dropping, [temporary_owner_name], {
            fn counted(&self, ty: Ty) -> bool {
                Flat.counted(ty)
            }
            fn pass(&self, callee: &Callee, k: usize, n: usize) -> Pass {
                Flat.pass(callee, k, n)
            }
            fn pass_value(&self, ty: Ty, k: usize, n: usize) -> Pass {
                Flat.pass_value(ty, k, n)
            }
            fn may_write(&self, callee: &Callee) -> bool {
                Flat.may_write(callee)
            }
            fn parts(&self, ty: Ty, v: Option<u32>, out: &mut Vec<Ty>) -> bool {
                Flat.parts(ty, v, out)
            }
            fn received(&self, item: DefId, k: usize, n: usize) -> Pass {
                Flat.received(item, k, n)
            }
            fn suspending(&self, _: DefId) -> bool {
                false
            }
            fn holds_coll(&self, ty: Ty) -> bool {
                Flat.holds_coll(ty)
            }
            fn holds_drop(&self, ty: Ty) -> Tri {
                if ty == Ty::STRING { Tri::Yes } else { Tri::No }
            }
        });
        let n = NodeIdx::from_raw(1);
        let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
        let blk = b.open_block();
        let p0 = local(&mut b, local_flags::PARAM);
        let a = b.get(p0, crate::ir::ReadMode::Copy, Ty::STRING, n);
        call(&mut b, 8, &[a], Ty::VOID);
        let root = b.close_block(blk, None, Ty::VOID, n);
        let mut body = b.finish(root, &[]).expect("verifies");
        let mut scratch = OwnScratch::default();
        crate::own::test_cx::run(&mut body, &Dropping, &mut scratch).expect("passes");
        let s = super::summary(&body, &Dropping, &scratch, None);
        assert_eq!(s.map(|s| (s.kept, s.borrows)), Some((0b1, 0b0)));
    }

    /// A parameter that only lends is not kept, one an owned argument
    /// takes is; a body whose result is a parameter's whole read returns
    /// it, unless it stores that parameter.
    #[test]
    fn a_summary_keeps_what_the_body_holds_and_names_the_returned_parameter() {
        let n = NodeIdx::from_raw(1);
        let (returns, s) = summarized(
            |b, p0, p1| {
                let a = b.get(p0, crate::ir::ReadMode::Copy, Ty::STRING, n);
                call(b, 8, &[a], Ty::VOID);
                let c = b.get(p1, crate::ir::ReadMode::Copy, Ty::STRING, n);
                call(b, 9, &[c], Ty::VOID);
                None
            },
            Ty::VOID,
        );
        assert_eq!(returns, None);
        assert_eq!(s.map(|s| (s.kept, s.borrows)), Some((0b10, 0b01)));
        let (returns, s) = summarized(
            |b, _, p1| Some(b.get(p1, crate::ir::ReadMode::Copy, Ty::STRING, n)),
            Ty::STRING,
        );
        assert_eq!((returns, s.and_then(|s| s.returns)), (Some(1), Some(1)));
        let (returns, _) = summarized(
            |b, p0, _| {
                let s = call(b, 7, &[], Ty::STRING);
                b.set(p0, s, n);
                Some(b.get(p0, crate::ir::ReadMode::Copy, Ty::STRING, n))
            },
            Ty::STRING,
        );
        assert_eq!(returns, None);
    }

    /// A summary may tentatively lend a parameter through a binding, but a
    /// binding passed on as an owned value cannot borrow. The parameter
    /// must keep its ownership until move transfers it into the binding.
    #[test]
    fn a_rejected_binding_borrow_restores_its_parameters_ownership() {
        struct Summarizing;
        crate::own::test_cx::own_cx!(
            Summarizing,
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
                fn copies(&self, ty: Ty) -> Tri {
                    Cx.copies(ty)
                }

                fn suspending(&self, _: DefId) -> bool {
                    false
                }
                fn summarizes(&self) -> bool {
                    true
                }
            }
        );
        let n = NodeIdx::from_raw(1);
        for (ty, callee, mode) in [Ty::STRING, UNIQ, OPEN]
            .into_iter()
            .flat_map(|ty| [(ty, 8, ReadMode::Borrow), (ty, 9, ReadMode::Move)])
        {
            let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
            let blk = b.open_block();
            let parameter = b.local(ty, Symbol::from_raw(0), local_flags::PARAM, n);
            let binding = b.local(ty, Symbol::from_raw(1), 0, n);
            let read = b.get(parameter, crate::ir::ReadMode::Copy, ty, n);
            b.set(binding, read, n);
            let value = b.get(binding, crate::ir::ReadMode::Copy, ty, n);
            call(&mut b, callee, &[value], Ty::VOID);
            let root = b.close_block(blk, None, Ty::VOID, n);
            let mut body = b.finish(root, &[]).expect("verifies");
            let mut scratch = OwnScratch::default();
            crate::own::test_cx::run(&mut body, &Summarizing, &mut scratch).expect("passes");
            assert!(scratch.uncopied().is_empty(), "{}", show(&body));
            let read = (0..body.len())
                .find(|&i| body.local_read(i) == Some(parameter))
                .expect("parameter read");
            assert_eq!(body.data[read][1], mode as u32, "{}", show(&body));
            let errors = verify_owned(&body, &Summarizing);
            assert!(errors.is_empty(), "{errors:?}\n{}", show(&body));
        }
    }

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
            super::WriteEffects::new(&b.finish(root, &[]).expect("verifies")).writes(&Flat)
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
            super::WriteEffects::new(&b.finish(root, &[]).expect("verifies")).writes(&Memory)
        };
        assert!(!writes(false, false));
        assert!(writes(true, false));
        assert!(!writes(false, true));
    }

    #[test]
    fn frame_only_preserves_marks_and_skips_root_work() -> Result<(), &'static str> {
        use super::frame::Query;
        use crate::ir::{Place, Topology, ref_word};
        let n = NodeIdx::from_raw(1);
        for width in [1, 64, 129] {
            let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
            let block = b.open_block();
            for _ in 0..width {
                let x = local(&mut b, 0);
                let r = local(&mut b, 0);
                let s = call(&mut b, 7, &[], Ty::STRING);
                b.set(x, s, n);
                let word = b.place(&Place::local(x));
                let at = b.emit(Tag::Ref, word, ref_word::LOCAL, Ty::STRING, n);
                b.set(r, at, n);
                let through = b.place(&format!("[*${}]", r.raw()).parse().map_err(|_| "place")?);
                let v = b.emit(Tag::Read, through, ReadMode::Use as u32, Ty::STRING, n);
                call(&mut b, 8, &[v], Ty::VOID);
            }
            let root = b.close_block(block, None, Ty::VOID, n);
            let body = b.finish(root, &[]).map_err(|_| "body")?;
            let topo = Topology::new(&body);
            let collect = |query: Query| {
                let mut marked = body.clone();
                let mut uses = Vec::new();
                let mut tables = super::frame::Tables::default();
                let ((), work) = crate::ir::flow::work::measure(|| {
                    query.run(&mut marked, &topo, &Cx, &mut tables, |i, l, frame, kind| {
                        if frame {
                            uses.push((i, l, kind));
                        }
                    });
                });
                (uses, marked, work)
            };
            let (all, all_marks, full) = collect(Query::All);
            let (frames, frame_marks, partial) = collect(Query::Frames);
            assert!(!all.is_empty());
            assert_eq!(all, frames);
            assert_eq!(all_marks, frame_marks);
            // One charge per address input and counted-type query.
            assert!(partial < full);
            assert!(full <= 4 * body.len(), "{width} locals: {full}");
        }
        Ok(())
    }

    #[test]
    fn every_cell_owner_lives_through_its_references_last_call() {
        let n = NodeIdx::from_raw(1);
        for count in [1, 66] {
            for suspends in [false, true] {
                let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
                let block = b.open_block();
                if suspends {
                    let point = call(&mut b, 8, &[], Ty::VOID);
                    b.body_mut().tags[point.0 as usize] = Tag::Await;
                }
                let mut owners = Vec::new();
                let mut refs = Vec::new();
                for _ in 0..count {
                    let owner = local(&mut b, 0);
                    let value = call(&mut b, 7, &[], Ty::STRING);
                    b.set(owner, value, n);
                    let place = b.place(&format!("[${}]", owner.raw()).parse().expect("place"));
                    // A counted view keeps this owner in a cell. The local
                    // view keeps the local's count live through the call.
                    b.emit(Tag::Ref, place, 0, Ty::STRING, n);
                    refs.push(b.emit(Tag::Ref, place, crate::ir::ref_word::LOCAL, Ty::STRING, n));
                    owners.push(owner.raw());
                }
                let use_at = call(&mut b, 8, &refs, Ty::VOID).0;
                let root = b.close_block(block, None, Ty::VOID, n);
                let mut body = b.finish(root, &[]).expect("verifies");
                let mut topo = crate::ir::Topology::default();
                topo.build(&body);
                let mut used = Vec::new();
                super::frame::Query::All.run(
                    &mut body,
                    &topo,
                    &Cx,
                    &mut super::frame::Tables::default(),
                    |i, l, frame, _| {
                        if i == use_at {
                            assert!(!frame);
                            used.push(l);
                        }
                    },
                );
                used.sort_stable();
                used.dedup();
                // A suspending root's cells hold no frame slot, but a
                // reference into one holds no count of it either.
                assert_eq!(used, owners, "count={count} suspends={suspends}");
            }
        }
    }
}

/// [`lent_values`] lists, with each value it lends, the values that
/// same-value coercions under it read, in both of its branches (#3116).
#[cfg(test)]
mod lent_value_tests {
    use super::lent_values;
    use crate::ir::{BodyKind, Coercion, Place, ReadMode, Tag, TirBuilder, local_flags};
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_types::Ty;

    /// Facts under which every same-value coercion lends.
    struct Lending;

    crate::own::test_cx::own_cx!(
        Lending,
        [temporary_owner_name, may_write, parts],
        lent = [pass, pass_value, received, holds_coll],
        {
            fn lends(&self, _: Ty, _: Ty) -> bool {
                true
            }
            fn counted(&self, _: Ty) -> bool {
                true
            }
        }
    );

    /// A `*mut T` local read, weakened to `*T`, then read as `&T` by a
    /// lending coercion: the coercion lends the weakening and the read
    /// under it, so the local roots what the reference points into.
    #[test]
    fn a_lending_coercion_lends_the_reads_under_its_operand() {
        let n = NodeIdx::from_raw(1);
        let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
        let blk = b.open_block();
        let local = b.local(Ty::I32, Symbol::from_raw(0), local_flags::PARAM, n);
        let at = b.place(&Place::local(local));
        let read = b.emit(Tag::Read, at, ReadMode::Borrow as u32, Ty::I32, n);
        let weak = b.coerce(Coercion::Weaken, crate::ir::NONE, read, Ty::BOOL, n);
        let lent = b.coerce(Coercion::Identity, crate::ir::NONE, weak, Ty::STRING, n);
        let root = b.close_block(blk, None, Ty::VOID, n);
        let body = b
            .finish_tolerating(root, &[], &[22])
            .expect("structurally valid");
        let mut out = Vec::new();
        lent_values(&body, &Lending, lent.0 as usize, &mut out);
        assert_eq!(out, vec![weak.0, read.0]);
    }
}
