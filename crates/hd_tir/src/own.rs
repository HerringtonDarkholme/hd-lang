//! The ownership pipeline (`docs/compiler/tir-v2.md`, "The ownership
//! passes") decides read modes, drops and count statements for one body
//! after checking and before emission. Checked TIR has `use` reads and no
//! ownership statements (invariant 22); the result satisfies invariant 23
//! ([`crate::ir::verify_owned`]). [`run`] executes these stages in order:
//!
//! - **Prepare places and values:** forward returned loans, normalize local
//!   references, expand struct copies, bind temporaries, remove local aliases,
//!   forward values, and place late operand reads. Each structural rewrite
//!   materializes before the next stage reads its changed instructions.
//! - **Insert ownership:** frame/cell analysis and storage planning feed
//!   insertion's initial read modes, lifetime ends and uniqueness checks.
//! - **Derive and optimize:** moves out of places, which apply their own
//!   edits first, then borrowing, moves, capture moves, known-null,
//!   hoisting and arm drops share one edit batch. Self-store narrowing and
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
    Word, slots, u32_of,
};

pub use hoist::{EntryTest, entry_test, loop_statements, loop_test};

pub(crate) mod abi;
pub(crate) mod append_copy;
pub(crate) mod arguments;
pub mod boundary;
pub(crate) mod cache;
pub(crate) mod call_args;
pub(crate) mod call_row;
pub(crate) mod capture_env;
pub(crate) mod captures;
pub(crate) mod child;
pub(crate) mod cold;
pub(crate) mod cold_row;
pub(crate) mod context;
pub(crate) mod copy_struct;
pub(crate) mod counts;
pub(crate) mod derive;
pub mod drop_flags;
mod elaborate;
pub mod flow;
pub(crate) mod frame;
pub(crate) mod join_results;
mod local_refs;
#[cfg(test)]
pub(crate) mod test_cx;
pub use frame::store_finds_empty;
mod effect_places;
mod element_checks;
mod readonly_elements;
pub use element_checks::ElementChecks;
pub(crate) mod hoist;
mod insert;
mod known;
mod late;
mod lent;
pub(crate) mod list_fill;
pub mod loans;
pub(crate) mod map_key;
pub(crate) mod map_probe_unique;
pub(crate) mod map_value;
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
pub use splice::{BatchInsert, edit_batch, insert_batch, reorder};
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
    /// It holds a type parameter declared `?Copy`, which an instance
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
}

impl ParameterMode {
    /// Read the release summary's existing 64-slot lending mask.
    #[must_use]
    pub fn with_lends(self, lends: u64, parameter: usize) -> Self {
        if self == Self::Owned && parameter < 64 && lends & (1 << parameter) != 0 {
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
    /// COW reuse, callbacks or writes. Unknown source calls are conservative.
    fn call_reads_storage_only(&self, _callee: &Callee) -> bool {
        false
    }

    /// Whether a cursor stores a copy of its map operand in its environment.
    fn copies_map_snapshot(&self, _callee: &Callee) -> bool {
        false
    }
    /// Whether this callee is the map-probe intrinsic. Its three-argument
    /// form inserts on a miss; the two-argument form never copies a key.
    fn is_map_probe(&self, _callee: &Callee) -> bool {
        false
    }
    /// Whether this callee only changes the list its first argument
    /// refers to in place and shares its buffer with nothing, copying a
    /// shared one it gives room: std's `list_room`, a reserve or shrink.
    fn keeps_unique(&self, _callee: &Callee) -> bool {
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
    /// Whether `callee`'s reference result is a plain address: a
    /// pointer's `as_ref` or `as_mut`. The default answers no.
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
    /// and hoisting read it.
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
    /// holds a type parameter declared `?Copy`, which an instance decides.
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

pub use crate::ir::{Loc, Role};

/// One value operand of an instruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Operand {
    pub value: u32,
    pub role: Role,
    pub at: Loc,
}

/// The value operands instruction `i` reads, in emission order, each with
/// its role and position: its value and provider [`slots`], which are the
/// operands of `Body::value_operands`, a call's providers, `With`'s and
/// `ContextNew`'s provider values, a block's tail, and the value operands
/// of control flow (a condition, a scrutinee, a `Return` or `Break`
/// value). Constants and `NONE` are left out. One definition serves the
/// passes, their verifier and the emitter, so all three agree on what a
/// use is.
pub fn operands(b: &Body, i: usize, out: &mut Vec<Operand>) {
    out.clear();
    let mut provider = 0;
    slots(b, i, |at, value, slot| {
        let role = match slot {
            Word::Value(role) => role,
            Word::Provider if b.tags[i] == Tag::ContextNew => {
                // Pair slots are emitted in order, including constants,
                // before the value-operand filter below.
                let role = Role::Arg(provider);
                provider += 1;
                role
            }
            Word::Provider | Word::ProviderRef => Role::Lend,
            Word::Block | Word::Inst => return,
        };
        if Ref(value).as_inst().is_some() && (value as usize) < b.len() {
            out.push(Operand { value, role, at });
        }
    });
}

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

/// The collection operands instruction `i` changes in place, as (`extra`
/// position, value): a push's, fill's or reserve's list, a map store's or
/// removal's map.
pub fn changed(b: &Body, i: usize) -> impl Iterator<Item = (u32, u32)> + '_ {
    use IntrinsicOp::{ListFill, ListPush, ListReserve, MapRemove, MapSet, MapSlotEntryMut};
    let [a, w] = b.data[i];
    let direct = b.tags[i] == Tag::Intrinsic
        && matches!(
            IntrinsicOp::from_u32(a),
            Some(ListPush | ListFill | ListReserve | MapSet | MapRemove | MapSlotEntryMut)
        );
    direct.then(|| (w + 1, b.record(w)[0])).into_iter()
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
            | Tag::MakeUnique
            | Tag::IsUnique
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
/// into what that reference refers to. What each one refers to must live
/// until the last use of `i`'s value.
pub(crate) fn lent_values(b: &Body, cx: &dyn OwnCx, i: usize, out: &mut Vec<u32>) {
    out.clear();
    if lending_coercion(b, cx, i) {
        out.push(b.data[i][0]);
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
            && !consumes(b, cx, i, op, NONE)
        {
            out.push(v);
        }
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

/// Consuming native components need not end the carrier's borrowed count
/// ownership. Its remaining counts follow the normal dependency-driven Drop.
pub(crate) fn consumes_counts(
    b: &Body,
    cx: &dyn OwnCx,
    i: usize,
    op: &Operand,
    owner: u32,
) -> bool {
    consumes(b, cx, i, op, owner) && !argument_lends_counts(b, cx, i, op)
}

pub(crate) fn consumes(b: &Body, cx: &dyn OwnCx, i: usize, op: &Operand, owner: u32) -> bool {
    consumes_operand(b, cx, i, op, owner, true)
}

fn consumes_operand(
    b: &Body,
    cx: &dyn OwnCx,
    i: usize,
    op: &Operand,
    owner: u32,
    check_defaults: bool,
) -> bool {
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
                Tag::Call | Tag::Await => {
                    let Some(callee) = b.callee(i) else {
                        return false;
                    };
                    // A default argument's body reads the earlier arguments
                    // themselves (invariant 15), so the call lends those.
                    let args = b.call_args(i);
                    let read_by_default = check_defaults
                        && args.iter().any(|&d| {
                            Ref(d).as_inst().is_some()
                                && b.tags.get(d as usize) == Some(&Tag::DefaultCall)
                                && b.call_args(d as usize).contains(&op.value)
                        });
                    !read_by_default && cx.pass(&callee, k as usize, n) == Pass::Owned
                }
                Tag::ContextNew => b
                    .record(a)
                    .get(2 * k as usize)
                    .is_some_and(|&key| cx.trait_value(Ty(key))),
                Tag::CallValue => {
                    let fn_ty = b.value_ty(a).unwrap_or(Ty::POISON);
                    cx.pass_value(fn_ty, k as usize, n) == Pass::Owned
                }
                _ => false,
            }
        }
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
            if op.role == Role::Dropped {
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
        // A default argument's reads are operands of its DefaultCall.
        // The one-use test above already rules them out here.
        if direct && consumes_operand(b, cx, u as usize, &op, tail_owner, false) {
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
    pub(crate) hoist: hoist::Tables,
    pub(crate) insert: insert::Tables,
    pub(crate) known: known::Tables,
    pub(crate) late: late::Tables,
    pub(crate) moves: moves::Tables,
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
    /// changes no decision). Hoisting reports the same for a check it
    /// lifts over such a call.
    #[must_use]
    pub fn relies(&self) -> u64 {
        self.derive.relies | self.hoist.relies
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
/// with mode `copy`, or a capture with mode `Copy`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Uncopied {
    /// The `Read`, or for a capture the `Closure` that makes it.
    pub inst: u32,
    /// For a capture, its row in `Body::cap_local`.
    pub capture: Option<u32>,
    /// The copied value's type.
    pub ty: Ty,
    /// `Maybe`: the type holds a `?Copy` type parameter, so only some
    /// instances copy a non-copyable value; `No`: every instance does.
    pub copies: Tri,
}

/// The copy verifier (`docs/compiler/ownership.md#raw-buffers`, "Raw Buffers"):
/// after the passes, no `Read` of a non-copyable type has mode `copy`
/// and no closure captures one by copy, since a copy is a retain of what
/// the value owns. Every finding goes to `out`, in instruction order. One
/// pass over the body's instructions and captures.
pub fn uncopied(b: &Body, cx: &dyn OwnCx, out: &mut Vec<Uncopied>) {
    out.clear();
    let mut last = (Ty::VOID, Tri::Yes);
    let mut copies = |t: Ty| {
        if last.0 != t {
            last = (t, cx.copies(t));
        }
        last.1
    };
    for i in 0..b.len() {
        match b.tags[i] {
            Tag::Read if b.data[i][1] == ReadMode::Copy as u32 => {
                let c = copies(b.ty[i]);
                if c != Tri::Yes {
                    out.push(Uncopied {
                        inst: u32_of(i),
                        capture: None,
                        ty: b.ty[i],
                        copies: c,
                    });
                }
            }
            Tag::Closure => {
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
                            ty: t,
                            copies: c,
                        });
                    }
                }
            }
            _ => {}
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
/// derivation through hoisting share one batch, as do final count producers.
/// The copy verifier ([`uncopied`]) leaves its findings in `scratch`.
/// Malformed insertion or splice inputs return their structural error.
pub fn run(b: &mut Body, cx: &dyn OwnCx, scratch: &mut OwnScratch) -> Result<(), String> {
    copy_captures(b, cx);
    scopes::lower(b)?;
    return_loan::forward_places(b, cx);
    local_refs::run(b, cx, &mut scratch.topo, &mut scratch.splice)?;
    copy_struct::expand(b, cx, &mut scratch.topo, &mut scratch.splice)?;
    temporaries::run(
        b,
        cx,
        &mut scratch.topo,
        &mut scratch.temporaries,
        &mut scratch.splice,
    )?;
    values::aliases(
        b,
        cx,
        &mut scratch.topo,
        &mut scratch.values,
        &mut scratch.splice,
    )?;
    values::forward(
        b,
        cx,
        &mut scratch.topo,
        &mut scratch.values,
        &mut scratch.splice,
    )?;
    late::run(
        b,
        &mut scratch.topo,
        cx,
        &mut scratch.late,
        &mut scratch.splice,
    )?;
    loans::share_counters(b, cx.temporary_owner_name())?;
    insert::run(b, cx, scratch)?;
    scratch.topo.build(b);
    scratch.splice.clear();
    if place_moves::run(
        b,
        &scratch.topo,
        cx,
        &mut scratch.place_moves,
        &mut scratch.splice,
    ) {
        splice::apply(b, &scratch.topo, &mut scratch.splice)?;
        scratch.splice.remap(&mut scratch.place_moves.empty_stores);
        scratch.topo.build(b);
    }
    let (topo, edits) = (&scratch.topo, &mut scratch.splice);
    derive::run(b, topo, cx, &mut scratch.derive);
    derive::apply(b, topo, &scratch.derive, edits);
    moves::run(b, topo, cx, &mut scratch.moves, edits);
    known::run(b, topo, cx, &mut scratch.known, edits);
    (scratch.known.empty_stores).extend_from_slice(&scratch.place_moves.empty_stores);
    hoist::run(b, topo, cx, &mut scratch.hoist, edits);
    known::place_arm_drops(b, &scratch.known, edits);
    splice::apply(b, topo, edits)?;
    edits.remap(&mut scratch.known.empty_stores);
    if self_store::applies(b) {
        scratch.topo.build(b);
        scratch.splice.clear();
        self_store::run(b, cx, &scratch.topo, &mut scratch.splice);
        splice::apply(b, &scratch.topo, &mut scratch.splice)?;
        scratch.splice.remap(&mut scratch.known.empty_stores);
    }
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
    plain::loan_ends(b, cx);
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
    scratch.topo.build(b);
    scratch.splice.clear();
    drop_flags::run(b, cx, &scratch.topo, &mut scratch.splice);
    splice::apply(b, &scratch.topo, &mut scratch.splice)?;
    // Each `Drop` of all of a buffer only this body holds, and that every
    // path reaching it holds, frees it (#2201, #2517).
    scratch.topo.build(b);
    hoist::mark_fresh_drops(b, cx, &scratch.topo);
    // Resident backend slots no longer require per-point serialized rows.
    // Keep the wire column readable for older artifacts and diagnostics.
    uncopied(b, cx, &mut scratch.uncopied);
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
    frame::uses(b, topo, cx, &mut t, |i, l, in_frame, kind| {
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
/// closure captures, or a parameter of `b` in `own` (those its own
/// exclusive copy relies on; none in a plain body) handed on
/// ([`forwarded_local`]). Only fields and variant payloads may follow: no
/// other dereference, no element, no top-level binding. A body with a
/// suspension point keeps the plain callee.
#[must_use]
pub fn exclusive_call(b: &Body, call: usize, relies: u64, own: u64) -> bool {
    if b.tags[call] != Tag::Call || b.tags.iter().any(|&t| t.is_await()) {
        return false;
    }
    let params = params(b);
    let exclusive_param = |l: u32| {
        (params.iter().position(|&p| p == l)).is_some_and(|k| k < 64 && own & (1 << k) != 0)
    };
    let args = b.call_args(call);
    (0..64).filter(|k| relies & (1 << k) != 0).all(|k| {
        let Some(i) = args
            .get(k)
            .and_then(|&v| Ref(v).as_inst())
            .map(|r| r.0 as usize)
        else {
            return false;
        };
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
        matches!(b.tags[i], Tag::Store | Tag::Ref | Tag::IsUnique)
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
    /// [`Self::list_headers`], built on the first raw load.
    headers: Vec<bool>,
}

impl<'a> AllocationOrigins<'a> {
    fn new(body: &'a Body, cx: &'a dyn OwnCx) -> Self {
        Self {
            body,
            cx,
            values: vec![OriginState::New; body.len()],
            locals: vec![OriginState::New; body.local_ty.len()],
            rooms: vec![None; body.len()],
            headers: Vec::new(),
        }
    }

    /// Per value, whether it is `address_of(&list)` ([`CallMemory::Address`])
    /// of a local list whose buffer no caller can reach: no parameter or
    /// capture, each whole store a new list, each reference to all of it
    /// an argument of a reserve (`OwnCx::keeps_unique`, which copies a
    /// buffer it does not own) or of `address_of`, or ended. A read of the
    /// list may hand its buffer on, but only into a place whose own write
    /// the summary already has. One pass over the body and its operands.
    fn list_headers(&self) -> Vec<bool> {
        let b = self.body;
        let mut unshared: Vec<bool> = (b.local_flags.iter())
            .map(|&f| f & crate::ir::local_flags::PARAM == 0)
            .collect();
        for c in &b.cap_local {
            unshared[c.idx()] = false;
        }
        // Per value, the local all of which it references, or `NONE`.
        let mut refs = vec![NONE; b.len()];
        let (mut ops, mut headers) = (Vec::new(), Vec::new());
        for i in 0..b.len() {
            flow::charge(1);
            let [a, w] = b.data[i];
            let p = b.view(a);
            let whole = p.local().filter(|_| p.whole()).unwrap_or(NONE);
            if b.tags[i] == Tag::Store && whole != NONE {
                unshared[whole as usize] &= Ref(w)
                    .as_inst()
                    .is_some_and(|v| b.tags[v.0 as usize] == Tag::NewList);
            } else if b.tags[i] == Tag::Ref {
                refs[i] = whole;
            } else if b.tags[i] == Tag::Coerce && refs.get(a as usize).is_some_and(|&l| l != NONE) {
                // A coercion of such a reference is that reference again.
                refs[i] = refs[a as usize];
                continue;
            }
            let memory = (b.tags[i] == Tag::Call)
                .then(|| b.callee(i))
                .flatten()
                .map(|c| (self.cx.keeps_unique(&c), self.cx.call_memory(&c)));
            operands(b, i, &mut ops);
            for op in &ops {
                let Some(&l) = refs.get(op.value as usize).filter(|&&l| l != NONE) else {
                    continue;
                };
                match memory {
                    Some((_, CallMemory::Address(_))) => headers.push((i, l)),
                    Some((true, _)) => {}
                    _ => unshared[l as usize] &= matches!(b.tags[i], Tag::Drop | Tag::LoanEnd),
                }
            }
        }
        let mut out = vec![false; b.len()];
        for (i, l) in headers {
            out[i] = unshared[l as usize];
        }
        out
    }

    /// The storage a raw address writes into when it derives from a
    /// `Buffer`'s room pointer (#2530): the storage holding that buffer,
    /// its one owner ([`OwnCx::room_pointer`]). A write into a local's own
    /// `UniqList` is private, into a parameter's that parameter's. The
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
                // A header load from a local list's own address.
                Some(CallMemory::Load(k)) => {
                    if self.headers.is_empty() {
                        self.headers = self.list_headers();
                    }
                    let header = b
                        .call_args(i)
                        .get(usize::from(k))
                        .and_then(|&v| Ref(v).as_inst());
                    if header.is_some_and(|v| self.headers[v.0 as usize]) {
                        Origin::Private
                    } else {
                        Origin::External
                    }
                }
                _ => Origin::External,
            },
            Tag::Read if !p.kinds(b).1 && self.cx.room_pointer(b, a) => places.source_at(b, a, i),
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
        let origin = origin.raw();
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
                if op.role == Role::Tail || !consumes(self.body, self.cx, i, op, NONE) {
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
    element_calls: std::sync::OnceLock<readonly_elements::Calls>,
    aliases: std::sync::OnceLock<Vec<memory_effects::ValueSource>>,
    pinned: std::sync::OnceLock<Vec<bool>>,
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
            element_calls: std::sync::OnceLock::new(),
            aliases: std::sync::OnceLock::new(),
            pinned: std::sync::OnceLock::new(),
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
    /// ([`Summary::writes`]): a store, uniqueness check, pin or move of a
    /// place that is not its own, a `&mut` or element reference of one that
    /// may need uniqueness, an in-place change of a collection read from
    /// one, a call `cx` says may write, or a call it cannot name (a function
    /// value, a trait value, the host, a provider, a default, a suspension).
    /// A place is its own when it is rooted at a local or a fresh value (a
    /// copy included), through the reads that name their place or an exact
    /// local-reference alias. Unknown references, further dereferences and
    /// pointer roots remain conservative; its caller reaches neither private
    /// storage nor a buffer made unique first.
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
            .element_calls
            .get_or_init(|| readonly_elements::Calls::new(b));
        let lending = census.lending(b, cx);
        // An address an inline reference binding holds splits nothing
        // unless a call in its access writes: each such call is an edge.
        let reach = census
            .accesses(b, cx, &lending, Some(&self.places), None)
            .map(|accesses| accesses.reach(b, &mut |_| false, true));
        let mut held = Vec::new();
        let mut origins = AllocationOrigins::new(b, cx);
        let mut out = BodyEffects {
            direct: Writes::default(),
            calls: Vec::new(),
        };
        // A borrowed result may expose the descriptor after the call. A
        // possible finalizer may change aliased state while locals die.
        // cost: one local census alongside the existing instruction walk.
        if self.suspends
            || b.sub_root
                .first()
                .is_some_and(|&root| cx.holds_local_ref(b.ty[root as usize]))
            || b.local_ty.iter().any(|&ty| {
                flow::charge(1);
                cx.holds_drop(ty) != Tri::No
            })
        {
            out.direct.shapes = u64::MAX;
        }
        for (i, &consumer) in lending.iter().enumerate() {
            if active.get(i) == Some(&false) || read_only_calls.get(i) == Some(&true) {
                continue;
            }
            flow::charge(1);
            let [a, _] = b.data[i];
            if cx.holds_drop(b.ty[i]) != Tri::No
                || (b.tags[i] == Tag::Return
                    && b.value_ty(a).is_some_and(|ty| cx.holds_local_ref(ty)))
            {
                out.direct.shapes = u64::MAX;
            }
            if b.tags[i] == Tag::CallValue {
                // Like rustc's &mut noalias / LLVM argument memory effects:
                // ref.excl.place and ref.excl.alias.conflict prevent an
                // unrelated alias from changing a live exclusive loan on
                // normal return. Only received local loans expose shapes.
                // Erased fn values cannot capture one (ref.local.escape.fn-capture).
                // Cost: one visit per operand, including arguments past bit 63.
                let mut writes = Writes {
                    shapes: 0,
                    ..Writes::EXTERNAL
                };
                for &value in std::iter::once(&a).chain(b.call_args(i)) {
                    flow::charge(1);
                    if b.value_ty(value).is_none_or(|ty| cx.holds_local_ref(ty)) {
                        writes.shapes |= self.places.reference_source(value).writes().shapes;
                    }
                }
                out.direct.join(writes);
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
                        CallMemory::Allocate | CallMemory::Derive(_) | CallMemory::Load(_) => {}
                        CallMemory::Address(k) => {
                            // A raw address can escape the checked loan graph.
                            out.direct.shapes |=
                                b.call_args(i).get(k as usize).map_or(u64::MAX, |&value| {
                                    self.places.reference_source(value).raw().writes().shapes
                                });
                        }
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
                Tag::Store
                | Tag::IsUnique
                | Tag::FlagSet
                | Tag::FlagClear
                | Tag::Read
                | Tag::Ref => match b.view(a).root {
                    Root::Ptr(p) if b.view(a).in_place(b) => origins.room(&self.places, p).writes(),
                    _ => self.places.source_at(b, a, i).writes(),
                },
                Tag::Intrinsic
                    if !matches!(IntrinsicOp::from_u32(a), None | Some(IntrinsicOp::Item)) =>
                {
                    let mut writes = Writes::default();
                    for (_, value) in changed(b, i) {
                        if let Some(read) = Ref(value)
                            .as_inst()
                            .filter(|r| b.tags[r.0 as usize] == Tag::Read)
                        {
                            let mut changed = self
                                .places
                                .source_at(b, b.data[read.0 as usize][0], i)
                                .writes();
                            // Collection mutation may release a replaced value.
                            // Keep its destruction external until it is modeled.
                            let ty = b.ty[read.0 as usize];
                            if changed.parameters != 0
                                && (cx.counted(ty) || cx.holds_drop(ty) != Tri::No)
                            {
                                changed = Writes::EXTERNAL;
                            }
                            writes.join(changed);
                        } else {
                            writes.join(Writes::EXTERNAL);
                        }
                    }
                    writes
                }
                _ => Writes::EXTERNAL,
            };
            if matches!(
                b.tags[i],
                Tag::IsUnique | Tag::FlagSet | Tag::FlagClear | Tag::Ref
            ) || (matches!(b.tags[i], Tag::Store | Tag::Read)
                && !matches!(b.view(a).root, Root::Ptr(_))
                && self.places.get(b, a).1)
            {
                writes = writes.elements();
            }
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
            } else if let Some(&end) = reach.as_ref().and_then(|reach| reach.get(i))
                && end != NONE
            {
                held.push((crate::ir::u32_of(i), end, writes));
            } else {
                out.direct.join(writes);
            }
        }
        held_edges(b, &held, active, read_only_calls, &mut out);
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

/// The edges of the addresses inline reference bindings hold
/// (`readonly_elements`): `held` lists each address, the last instruction
/// its access may reach, and the write its split would be, by address.
/// Each call in an access writes that address's write when the call
/// writes at all. One sweep over the instructions keeps a count per
/// written parameter bit of the accesses open there, so each call gets
/// one edge whatever the accesses' overlap.
///
/// cost: O(instructions + addresses): an address's write is external or
/// one parameter, so opening or closing an access is O(1).
fn held_edges(
    b: &Body,
    held: &[(u32, u32, memory_effects::Writes)],
    active: &[bool],
    read_only_calls: &[bool],
    out: &mut memory_effects::BodyEffects,
) {
    use memory_effects::{CallEffect, Transfer, Writes};
    if held.is_empty() {
        return;
    }
    // Accesses by their last instruction, for closing (`held` is already
    // in address order, for opening).
    let mut start = vec![0u32; b.len() + 1];
    for &(_, end, _) in held {
        flow::charge(1);
        start[end as usize + 1] += 1;
    }
    for k in 0..b.len() {
        start[k + 1] += start[k];
    }
    let mut fill = start.clone();
    let mut closing = vec![0u32; held.len()];
    for (k, &(_, end, _)) in held.iter().enumerate() {
        flow::charge(1);
        closing[fill[end as usize] as usize] = crate::ir::u32_of(k);
        fill[end as usize] += 1;
    }
    let mut external = 0u32;
    let mut bits = [0u32; 64];
    let mut open = Writes::default();
    let mut change = |w: Writes, add: bool, open: &mut Writes| {
        let count = if w.external {
            &mut external
        } else if let Some(k) = (w.parameters != 0).then(|| w.parameters.trailing_zeros()) {
            &mut bits[k as usize]
        } else {
            return;
        };
        if add {
            *count += 1;
        } else {
            *count -= 1;
        }
        let on = *count > 0;
        if w.external {
            open.external = on;
        } else if on {
            open.parameters |= w.parameters;
        } else {
            open.parameters &= !w.parameters;
        }
    };
    let mut next = 0;
    for i in 0..b.len() {
        flow::charge(1);
        while let Some(&(address, _, w)) = held.get(next)
            && (address as usize) < i
        {
            change(w, true, &mut open);
            next += 1;
        }
        let writes = if open.external {
            Writes::EXTERNAL
        } else {
            open
        };
        if writes.any()
            && b.tags[i] == Tag::Call
            && active.get(i) != Some(&false)
            && read_only_calls.get(i) != Some(&true)
            && let Some(callee) = b.callee(i)
        {
            out.calls.push(CallEffect {
                instruction: crate::ir::u32_of(i),
                callee,
                transfer: Transfer::Any(writes),
            });
        }
        for &k in &closing[start[i] as usize..start[i + 1] as usize] {
            flow::charge(1);
            change(held[k as usize].2, false, &mut open);
        }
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

/// [`writes_in`] for a body the ownership passes have run on: a shared
/// `Ref` writes nothing. Before the passes an element reference may still
/// need its list made unique; insertion makes that an `IsUnique` of its
/// own (`insert`, "Element references"), which this query sees as a write,
/// so the `Ref` after it only reads.
#[must_use]
pub fn owned_writes_in(
    b: &Body,
    range: std::ops::Range<usize>,
    may_write: &dyn Fn(&Callee) -> bool,
) -> bool {
    let effects = WriteEffects::new(b);
    range.into_iter().any(|i| {
        flow::charge(1);
        !(b.tags[i] == Tag::Ref && b.data[i][1] & crate::ir::ref_word::MUT == 0)
            && write_at(&effects, i, may_write, None)
    })
}

fn write_at(
    effects: &WriteEffects<'_>,
    i: usize,
    may_write: &dyn Fn(&Callee) -> bool,
    mut origins: Option<&mut AllocationOrigins<'_>>,
) -> bool {
    let b = effects.body;
    let place = |word| effects.places.get(b, word);
    let read = |v: u32| {
        Ref(v)
            .as_inst()
            .filter(|i| b.tags[i.0 as usize] == Tag::Read)
    };
    let [a, w] = b.data[i];
    match b.tags[i] {
        Tag::Store | Tag::IsUnique | Tag::FlagSet | Tag::FlagClear => {
            !place(a).0
                && !origins
                    .as_mut()
                    .is_some_and(|origins| origins.owns_pointer_place(a, i))
        }
        // A move out of a place the body does not own; before the
        // passes, a read of a pointer's target is one too, since
        // `Ptr.read` moves its value out (`module.rt.ptr.read`).
        Tag::Read => {
            (w == ReadMode::Move as u32
                || (w == ReadMode::Use as u32 && matches!(b.view(a).root, Root::Ptr(_))))
                && !place(a).0
                && !origins
                    .as_mut()
                    .is_some_and(|origins| origins.owns_pointer_place(a, i))
        }
        Tag::Ref => {
            let writes = matches!(place(a), (false, elem) if elem || w & crate::ir::ref_word::MUT != 0)
                && !origins
                    .as_mut()
                    .is_some_and(|origins| origins.owns_pointer_place(a, i));
            if !writes || w & crate::ir::ref_word::MUT != 0 {
                return writes;
            }
            let pinned = effects.pinned.get_or_init(|| {
                let mut elements = Vec::new();
                insert::pinned_elements(b, &Topology::new(b), &mut elements);
                elements
            });
            !pinned[i]
        }
        Tag::Intrinsic => {
            matches!(IntrinsicOp::from_u32(a), None | Some(IntrinsicOp::Item))
                || changed(b, i)
                    .any(|(_, v)| read(v).is_none_or(|r| !place(b.data[r.0 as usize][0]).0))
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

    use super::{OwnScratch, Pass, Tri, run};
    use crate::ir::{
        Body, BodyKind, Callee, NONE, Providers, ReadMode, Tag, TirBuilder, local_flags,
        verify_owned,
    };
    use hd_base::SliceSort as _;
    use hd_base::{DefId, LocalId, NodeIdx, Symbol};
    use hd_types::{Ty, TyList};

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
    /// A counted type that holds a `?Copy` type parameter.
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
            super::flow::charge(1);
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
        run(&mut body, cx, &mut OwnScratch::default()).expect("passes");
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
                Tag::Read | Tag::Drop | Tag::LoanEnd | Tag::Store | Tag::Ref | Tag::IsUnique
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
                if tag == Tag::Ref && b.data[i][1] & crate::ir::ref_word::PINS != 0 {
                    line.push_str(" pins");
                }
                if tag == Tag::IsUnique && b.data[i][1] == crate::ir::unique_word::HOISTED {
                    line.push_str(" hoisted");
                }
                if tag == Tag::IsUnique && b.data[i][1] == crate::ir::unique_word::DEFERRED_INIT {
                    line.push_str(" deferred-init");
                }
                if tag == Tag::IsUnique && b.data[i][1] == crate::ir::unique_word::DEFERRED_CACHE {
                    line.push_str(" deferred-cache");
                }
                if tag == Tag::IsUnique && b.data[i][1] == crate::ir::unique_word::DEFERRED {
                    line.push_str(" deferred");
                }
                if tag == Tag::IsUnique && b.data[i][1] == crate::ir::unique_word::FRESH {
                    line.push_str(" fresh");
                }
                if tag == Tag::IsUnique && b.data[i][1] == crate::ir::unique_word::REPEAT {
                    line.push_str(" repeat");
                }
                if tag == Tag::IsUnique && b.data[i][1] == crate::ir::unique_word::CARRIED {
                    line.push_str(" carried");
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
        for [at, word, ..] in &b.stable_lists {
            if let Some(p) = b.decode_place(*word) {
                let _ = writeln!(out, "stable %{at} {p}");
            }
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

    struct Shapes;
    crate::own_cx!(
        Shapes,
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
    fn dynamic_calls_invalidate_only_received_shapes() -> Result<(), String> {
        use super::memory_effects::Writes;
        use crate::ir::{Place, PlaceRoot, Proj, ref_word};
        for case in [
            "unrelated",
            "whole",
            "element",
            "aggregate",
            "wide",
            "await",
        ] {
            let n = NodeIdx::from_raw(1);
            let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
            let block = b.open_block();
            let xs = b.local(LOCAL_REF, Symbol::NONE, local_flags::PARAM, n);
            let function = b.const_value(Ty::I32, 0);
            let mut args = Vec::new();
            if matches!(case, "whole" | "wide") {
                if case == "wide" {
                    args.resize(70, function);
                }
                args.push(b.get(xs, LOCAL_REF, n));
            } else if case == "element" {
                let index = b.const_value(Ty::I32, 0);
                let place = b.place(&Place {
                    root: PlaceRoot::Local(xs),
                    proj: vec![Proj::Deref, Proj::Elem(index)],
                });
                args.push(b.emit(Tag::Ref, place, ref_word::LOCAL, LOCAL_REF, n));
            } else if case == "aggregate" {
                // An opaque value carrying a loan supplies no exact origin.
                args.push(call(&mut b, 8, &[], LOCAL_REF));
            }
            let record = b.call_args_record(&args, Providers::None);
            let tag = if case == "await" {
                Tag::AwaitValue
            } else {
                Tag::CallValue
            };
            b.emit(tag, function.0, record, Ty::VOID, n);
            let root = b.close_block(block, None, Ty::VOID, n);
            let body = b.finish(root, &[]).map_err(|e| format!("{case}: {e:?}"))?;
            let effects = super::WriteEffects::new(&body)
                .equation(&Shapes)
                .evaluate(|_| Writes::default());
            assert!(effects.external, "memory effects stay unknown: {case}");
            let expected = match case {
                "unrelated" | "element" => 0,
                "whole" | "wide" => 1,
                _ => u64::MAX,
            };
            assert_eq!(effects.shapes, expected, "{case}: {effects:?}");
        }
        Ok(())
    }

    #[test]
    fn shape_equations_keep_replacements_aliases_and_escapes_conservative() -> Result<(), String> {
        use crate::ir::{Place, PlaceRoot, Proj};
        for case in [
            "replace",
            "alias",
            "address",
            "element-address",
            "returned",
            "implicit",
            "callback",
            "finalizer",
        ] {
            let n = NodeIdx::from_raw(1);
            let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
            let block = b.open_block();
            let parameter = b.local(LOCAL_REF, Symbol::NONE, local_flags::PARAM, n);
            let mut tail = None;
            let mut result = Ty::VOID;
            match case {
                "replace" | "alias" => {
                    let mut proj = vec![Proj::Deref];
                    if case == "alias" {
                        proj.push(Proj::Deref);
                    }
                    let place = b.place(&Place {
                        root: PlaceRoot::Local(parameter),
                        proj,
                    });
                    let value = b.const_value(Ty::I32, 0);
                    b.emit(Tag::Store, place, value.0, Ty::VOID, n);
                }
                "address" => {
                    let value = b.get(parameter, LOCAL_REF, n);
                    call(&mut b, 20, &[value], Ty::I32);
                }
                "element-address" => {
                    let index = b.const_value(Ty::I32, 0);
                    let place = b.place(&Place {
                        root: PlaceRoot::Local(parameter),
                        proj: vec![Proj::Deref, Proj::Elem(index)],
                    });
                    let value = b.emit(Tag::Ref, place, crate::ir::ref_word::LOCAL, LOCAL_REF, n);
                    call(&mut b, 20, &[value], Ty::I32);
                }
                "returned" => {
                    let value = b.get(parameter, LOCAL_REF, n);
                    b.emit(Tag::Return, value.0, NONE, Ty::NEVER, n);
                    result = Ty::NEVER;
                }
                "implicit" => {
                    tail = Some(b.get(parameter, LOCAL_REF, n));
                    result = LOCAL_REF;
                }
                "callback" => {
                    call(&mut b, 8, &[], Ty::VOID);
                }
                "finalizer" => {
                    b.local(HOOKED, Symbol::NONE, local_flags::PARAM, n);
                }
                _ => return Err(format!("unknown shape test {case}")),
            }
            let root = b.close_block(block, tail, result, n);
            let body = b.finish(root, &[]).map_err(|e| format!("{case}: {e:?}"))?;
            let effects = super::WriteEffects::new(&body)
                .equation(&Shapes)
                .evaluate(|_| super::memory_effects::Writes::EXTERNAL);
            assert!(!effects.keeps_shape(0), "{case}: {effects:?}");
            if matches!(case, "address" | "replace") {
                assert_eq!(effects.shapes, 1, "{case}: {effects:?}");
            }
            if matches!(case, "address" | "returned" | "implicit" | "finalizer") {
                assert!(!effects.any(), "shape escape alone is not a write: {case}");
            }
        }
        Ok(())
    }

    #[test]
    fn element_shape_equations_count_linear_body_and_alias_work() -> Result<(), String> {
        use super::memory_effects::Writes;
        use crate::ir::{Place, PlaceRoot, Proj};
        let run = |width: usize, depth: usize, element: bool| -> Result<usize, String> {
            let n = NodeIdx::from_raw(1);
            let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
            let block = b.open_block();
            let parameter = b.local(LOCAL_REF, Symbol::NONE, local_flags::PARAM, n);
            let index = b.const_value(Ty::prim(hd_types::Prim::Usize), 0);
            let replacement = b.const_value(Ty::I32, 7);
            for _ in 0..width {
                let mut alias = parameter;
                for _ in 0..depth {
                    let value = b.get(alias, LOCAL_REF, n);
                    alias = b.local(LOCAL_REF, Symbol::NONE, 0, n);
                    b.set(alias, value, n);
                }
                let mut proj = vec![Proj::Deref];
                if element {
                    proj.push(Proj::Elem(index));
                }
                let place = b.place(&Place {
                    root: PlaceRoot::Local(alias),
                    proj,
                });
                b.emit(Tag::Store, place, replacement.0, Ty::VOID, n);
            }
            let root = b.close_block(block, None, Ty::VOID, n);
            let body = b.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
            let (equation, work) =
                super::flow::work::measure(|| super::WriteEffects::new(&body).equation(&Shapes));
            assert_eq!(
                equation.direct,
                if element {
                    Writes::parameter(0).elements()
                } else {
                    Writes::parameter(0)
                }
            );
            assert!(work <= 40 * body.len(), "{width}x{depth}: {work}");
            Ok(work)
        };
        let n = run(250, 20, true)?;
        let four_n = run(1_000, 20, true)?;
        assert!(four_n <= 5 * n, "n: {n}; 4n: {four_n}");
        run(1_000, 20, false)?;
        run(20, 1_000, true)?;
        Ok(())
    }

    /// #2530: a raw write through an address derived from a parameter's
    /// room pointer is that parameter's, one through the header of a local
    /// list only new lists fill is private, and one through an unknown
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
        // The address's source: 0 a room, 1 unknown, 2 a new list's
        // header, 3 the header of a list a call filled.
        let (ptr, unknown, list) = (0, 1, 2);
        let cases = [(1, 1, 0), (1000, 1, 0), (1, 20, 0), (1000, 20, 0)];
        let cases = cases
            .into_iter()
            .chain([(1, 1, 1), (1000, 1, 2), (1, 20, 2), (1, 1, 3)]);
        for (width, depth, source) in cases {
            let n = NodeIdx::from_raw(1);
            let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
            let block = b.open_block();
            let parameter = b.local(Ty::I32, Symbol::NONE, local_flags::PARAM, n);
            let local = b.local(LIST, Symbol::NONE, 0, n);
            let value = if source == list {
                let empty = b.words_record(&[]);
                b.emit(Tag::NewList, NONE, empty, LIST, n)
            } else {
                call(&mut b, 7, &[], LIST)
            };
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
                super::flow::work::measure(|| super::WriteEffects::new(&body).equation(&Raw));
            let expected = match source {
                0 => Writes::parameter(0),
                2 => Writes::default(),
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
                    address = b.get(alias, Ty::I32, n);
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
            let (effects, work) = super::flow::work::measure(|| {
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
                let r1 = b.get(x, Ty::STRING, NodeIdx::from_raw(1));
                call(b, 9, &[r1], Ty::VOID);
                let r2 = b.get(x, Ty::STRING, NodeIdx::from_raw(1));
                let r3 = b.get(p, Ty::STRING, NodeIdx::from_raw(1));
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
            let first = b.get(x, ty, n);
            call(&mut b, 9, &[first], Ty::VOID);
            let second = b.get(x, ty, n);
            call(&mut b, 9, &[second], Ty::VOID);
        }
        let root = b.close_block(blk, None, Ty::VOID, n);
        let mut body = b.finish(root, &[]).expect("verifies");
        let mut scratch = OwnScratch::default();
        run(&mut body, &Cx, &mut scratch).expect("passes");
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
                let r = b.get(kept, Ty::STRING, n);
                call(b, 8, &[r], Ty::VOID);
                let t = call(b, 7, &[], Ty::STRING);
                b.set(fresh, t, n);
                // A call between keeps the local (`values::forward`).
                call(b, 8, &[], Ty::VOID);
                let r = b.get(fresh, Ty::STRING, n);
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
                let r = b.get(once, Ty::STRING, n);
                call(b, 9, &[r], Ty::VOID);
                // A store again starts a new value (step 7a).
                let s = call(b, 7, &[], Ty::STRING);
                b.set(once, s, n);
                let r = b.get(once, Ty::STRING, n);
                call(b, 9, &[r], Ty::VOID);
                let t = call(b, 7, &[], Ty::STRING);
                b.set(kept, t, n);
                call(b, 8, &[], Ty::VOID);
                let r = b.get(kept, Ty::STRING, n);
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
                    let r = b.get(repeated, Ty::STRING, n);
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

    /// Rules 5 and 6: an `IsUnique` of the collection before each change
    /// of it (a push, an element store, each list on the path outermost
    /// first); a push through an element names the element's place, which
    /// it reads again after the checks; and an `IsUnique` of
    /// the list before an element reference. The element reference addresses the buffer, not the
    /// local, so the local (of a type with no counted leaf here) takes no
    /// cell and no drop.
    #[test]
    fn changes_and_element_references_make_their_collection_unique() {
        use crate::ir::IntrinsicOp;
        let n = NodeIdx::from_raw(1);
        let us = Ty::prim(hd_types::Prim::Usize);
        let text = passes(
            |b| {
                let xs = b.local(us, Symbol::from_raw(0), local_flags::PARAM, n);
                let list = call(b, 6, &[], us);
                let i = call(b, 6, &[], us);
                let e = b.element(list, i, us, n);
                let rec = b.refs_record(&[e, i]);
                b.emit(
                    Tag::Intrinsic,
                    IntrinsicOp::ListPush as u32,
                    rec,
                    Ty::VOID,
                    n,
                );
                let word = b.place(
                    &format!("[%{} [%{}] .0 [%{}]]", list.0, i.0, i.0)
                        .parse()
                        .expect("place"),
                );
                b.emit(Tag::Store, word, i.0, Ty::VOID, n);
                let word = b.place(
                    &format!("[${} [%{}]]", xs.raw(), i.0)
                        .parse()
                        .expect("place"),
                );
                b.emit(Tag::Ref, word, 1, us, n);
                None
            },
            Ty::VOID,
        );
        assert_eq!(
            text,
            "%0 Call\n%1 Call\n%2 Read borrow [%0 [%1]]\n%3 IsUnique [%0]\n\
             %4 IsUnique [%0 [%1]]\n%5 Read borrow [%0 [%1]]\n%6 Intrinsic %5 %1\n\
             %7 IsUnique [%0]\n%8 IsUnique [%0 [%1] .0]\n%9 Store [%0 [%1] .0 [%1]] %1\n\
             %10 IsUnique [$0]\n%11 Ref [$0 [%1]]\n\
             %12 Block [%0 %1 %2 %3 %4 %5 %6 %7 %8 %9 %10 %11]\n"
        );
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
                let r1 = b.get(x, Ty::STRING, n);
                call(b, 8, &[r1], Ty::VOID);
                let r2 = b.get(x, Ty::STRING, n);
                let t = call(b, 7, &[], Ty::STRING);
                b.set(x, t, n);
                call(b, 8, &[r2], Ty::VOID);
                let r3 = b.get(x, Ty::STRING, n);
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
                let h = b.get(list, us, n);
                let i = call(b, 6, &[], us);
                let word = b.place(&format!("[%{} [%{}]]", h.0, i.0).parse().expect("place"));
                let e = b.emit(Tag::Read, word, ReadMode::Use as u32, Ty::STRING, n);
                b.set(item, e, n);
                let r = b.get(item, Ty::STRING, n);
                call(b, 8, &[r], Ty::VOID);
                let o = call(b, 6, &[], us);
                let word = b.place(&format!("[*%{} .0]", o.0).parse().expect("place"));
                let f = b.emit(Tag::Read, word, ReadMode::Use as u32, Ty::STRING, n);
                call(b, 8, &[f], Ty::VOID);
                None
            },
            Ty::VOID,
        );
        assert!(text.contains("Read borrow [%2 [%3]]"), "{text}");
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
            run(&mut body, &Cx, &mut OwnScratch::default()).expect("passes");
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
        run(&mut body, &Cx, &mut scratch).expect("passes");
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
                vec![b.get(p, Ty::STRING, n)]
            } else {
                vec![]
            };
            call(&mut b, 8, &args, Ty::VOID);
            call(&mut b, 8, &[r], Ty::VOID);
            // Keeps the owned parameter, and so its referent, past the span.
            let whole = b.get(p, Ty::STRING, n);
            call(&mut b, 8, &[whole], Ty::VOID);
            let root = b.close_block(blk, None, Ty::VOID, n);
            b.finish(root, &[]).expect("verifies")
        };
        let passes = |mut body: Body, excl: bool| {
            if excl {
                body.sub_flags[0] |= EXCLUSIVE;
            }
            let mut scratch = OwnScratch::default();
            run(&mut body, &Cx, &mut scratch).expect("passes");
            let errs = verify_owned(&body, &Cx);
            assert!(errs.is_empty(), "{errs:?}\n{}", show(&body));
            (show(&body), scratch.relies(), body)
        };
        let (text, relies, _) = passes(build(false), false);
        assert!(text.contains("Read copy [*$0 .0]") && relies == 0, "{text}");
        let (text, relies, _) = passes(build(true), true);
        assert!(text.contains("Read copy [*$0 .0]") && relies == 0, "{text}");
        let (text, relies, mut body) = passes(build(false), true);
        assert!(
            text.contains("Read borrow [*$0 .0]") && relies == 1,
            "{text}"
        );
        body.sub_flags[0] &= !EXCLUSIVE;
        assert!(!verify_owned(&body, &Cx).is_empty(), "{text}");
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
            let whole = b.get(p, Ty::STRING, n);
            call(&mut b, 8, &[whole], Ty::VOID);
            let root = b.close_block(blk, None, Ty::VOID, n);
            b.finish(root, &[]).expect("verifies")
        };
        let passes = |mut body: Body, excl: bool| {
            if excl {
                body.sub_flags[0] |= EXCLUSIVE;
            }
            let mut scratch = OwnScratch::default();
            run(&mut body, &Cx, &mut scratch).expect("passes");
            let errs = verify_owned(&body, &Cx);
            assert!(errs.is_empty(), "{errs:?}\n{}", show(&body));
            (show(&body), scratch.relies(), body)
        };
        let (text, relies, _) = passes(build("[*$1 .0]"), false);
        assert!(text.contains("Read copy [*$0 .0]") && relies == 0, "{text}");
        let (text, relies, _) = passes(build("[*$0 .0]"), true);
        assert!(text.contains("Read copy [*$0 .0]") && relies == 0, "{text}");
        let (text, relies, mut body) = passes(build("[*$1 .0]"), true);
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
            let whole = b.get(q, Ty::STRING, n);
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
            let whole = b.get(p, Ty::STRING, n);
            call(&mut b, 8, &[whole], Ty::VOID);
            let root = b.close_block(blk, None, Ty::VOID, n);
            b.finish(root, &[]).expect("verifies")
        };
        let passes = |mut body: Body| {
            body.sub_flags[0] |= EXCLUSIVE;
            let mut scratch = OwnScratch::default();
            run(&mut body, &Cx, &mut scratch).expect("passes");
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

    /// The verifier wants a change's operand to read its place right after
    /// the place's `IsUnique`, with nothing that may write between that
    /// read and the change.
    #[test]
    fn the_verifier_wants_a_change_to_read_its_place_after_its_check() {
        use crate::ir::IntrinsicOp;
        let n = NodeIdx::from_raw(1);
        let build = |unique: bool, call_between: bool| {
            let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
            let blk = b.open_block();
            let a = b.local(LIST, Symbol::from_raw(0), local_flags::PARAM, n);
            let word = a.raw() | crate::ir::place::BARE_LOCAL;
            let s = call(&mut b, 7, &[], Ty::STRING);
            if unique {
                b.emit(Tag::IsUnique, word, 0, Ty::VOID, n);
            }
            let h = b.emit(Tag::Read, word, ReadMode::Borrow as u32, LIST, n);
            if call_between {
                call(&mut b, 8, &[], Ty::VOID);
            }
            let rec = b.refs_record(&[h, s]);
            b.emit(
                Tag::Intrinsic,
                IntrinsicOp::ListPush as u32,
                rec,
                Ty::VOID,
                n,
            );
            let root = b.close_block(blk, None, Ty::VOID, n);
            b.finish_tolerating(root, &[], &[22]).expect("valid")
        };
        let found = |body: &Body| {
            verify_owned(body, &Cx)
                .iter()
                .any(|e| e.what.contains("no read of its place"))
        };
        assert!(!found(&build(true, false)));
        assert!(found(&build(false, false)));
        assert!(found(&build(true, true)));
    }

    /// An `IsUnique` rooted at a value stores the buffer it leaves in that
    /// value alone, so the verifier rejects one whose value reads a local's
    /// place, which would keep the old buffer, and accepts a call's result.
    #[test]
    fn the_verifier_wants_a_check_rooted_at_a_value_to_read_no_place() {
        use crate::ir::IntrinsicOp;
        let n = NodeIdx::from_raw(1);
        let build = |from_local: bool| {
            let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
            let blk = b.open_block();
            let a = b.local(LIST, Symbol::from_raw(0), local_flags::PARAM, n);
            let s = call(&mut b, 7, &[], Ty::STRING);
            let h = if from_local {
                let word = a.raw() | crate::ir::place::BARE_LOCAL;
                b.emit(Tag::Read, word, ReadMode::Borrow as u32, LIST, n)
            } else {
                call(&mut b, 8, &[], LIST)
            };
            let word = b.place(&format!("[%{}]", h.0).parse().expect("place"));
            b.emit(Tag::IsUnique, word, 0, Ty::VOID, n);
            let rec = b.refs_record(&[h, s]);
            let push = IntrinsicOp::ListPush as u32;
            b.emit(Tag::Intrinsic, push, rec, Ty::VOID, n);
            let root = b.close_block(blk, None, Ty::VOID, n);
            b.finish_tolerating(root, &[], &[22]).expect("valid")
        };
        let found = |body: &Body| {
            verify_owned(body, &Cx)
                .iter()
                .any(|e| e.what.contains("leaves its buffer in no place"))
        };
        assert!(found(&build(true)));
        assert!(!found(&build(false)));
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
                let r = b.get(x, Ty::STRING, n);
                call(b, 9, &[r], Ty::VOID);
                let r = b.get(y, Ty::STRING, n);
                call(b, 9, &[r], Ty::VOID);
                let then = b.close_block(then, None, Ty::VOID, n);
                let els = b.open_block();
                let r = b.get(x, Ty::STRING, n);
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
        let r = b.get(x, HOOKED, n);
        call(&mut b, 9, &[r], Ty::VOID);
        let els = b.close_block(els, None, Ty::VOID, n);
        let arms = b.refs_record(&[then, els]);
        b.emit(Tag::If, c.0, arms, Ty::VOID, n);
        let root = b.close_block(blk, None, Ty::VOID, n);
        let mut body = b.finish(root, &[]).expect("verifies");
        run(&mut body, &Cx, &mut OwnScratch::default()).expect("passes");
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
                let r = b.get(x, Ty::STRING, n);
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
            let r = b.get(x, HOOKED, at);
            call(&mut b, 9, &[r], Ty::VOID);
            let then = b.close_block(then, None, Ty::VOID, at);
            let arms = b.refs_record(&[then]);
            b.emit(Tag::If, c.0, arms, Ty::VOID, at);
        }
        let root = b.close_block(blk, None, Ty::VOID, at);
        let mut body = b.finish(root, &[]).expect("verifies");
        run(&mut body, &Cx, &mut OwnScratch::default()).expect("passes");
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
        let r = b.get(x, HOOKED, at);
        call(&mut b, 9, &[r], Ty::VOID);
        let root = b.close_block(blk, None, Ty::VOID, at);
        b.finish(root, &[]).expect("verifies")
    }

    #[test]
    fn the_flag_pass_works_linearly_past_a_run_of_drops() {
        let work = |n| {
            let mut body = flagged_after_counts(n);
            let ((), work) = super::flow::work::measure(|| {
                run(&mut body, &Cx, &mut OwnScratch::default()).expect("passes");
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
                let r = b.get(x, Ty::STRING, n);
                call(b, 9, &[r], Ty::VOID);
                let s = call(b, 7, &[], Ty::STRING);
                b.set(y, s, n);
                let a = call(b, 7, &[], Ty::STRING);
                let t = call(b, 7, &[], Ty::STRING);
                let aw = call(b, 8, &[a], Ty::VOID);
                b.body_mut().tags[aw.0 as usize] = Tag::Await;
                call(b, 9, &[t], Ty::VOID);
                let r = b.get(y, Ty::STRING, n);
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
        run(&mut body, &Cx, &mut OwnScratch::default()).expect("passes");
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
                let moved = b.get(x, Ty::STRING, n);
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

    /// A loop whose iteration block changes a list (`ListPush` over a
    /// string-typed stand-in), behind an entry test of a constant:
    /// `header` builds the header value the change reads, `extra` adds
    /// statements after it, `pure_prefix` says whether the entry test's
    /// prefix is pure.
    fn loop_body(
        b: &mut TirBuilder,
        header: &dyn Fn(&mut TirBuilder) -> crate::ir::Ref,
        extra: &dyn Fn(&mut TirBuilder),
        pure_prefix: bool,
    ) {
        use crate::ir::IntrinsicOp;
        let n = NodeIdx::from_raw(1);
        let us = Ty::prim(hd_types::Prim::Usize);
        let lp = b.open_loop();
        let body = b.open_block();
        if !pure_prefix {
            call(b, 6, &[], us);
        }
        let yes = b.const_value(Ty::BOOL, 1);
        let eb = b.open_block();
        let h = header(b);
        let k = b.const_value(us, 1);
        let rec = b.refs_record(&[h, k]);
        b.emit(
            Tag::Intrinsic,
            IntrinsicOp::ListPush as u32,
            rec,
            Ty::VOID,
            n,
        );
        extra(b);
        let els = b.close_block(eb, None, Ty::VOID, n);
        let tb = b.open_block();
        b.emit(Tag::Break, lp.0.raw(), NONE, Ty::NEVER, n);
        let then = b.close_block(tb, None, Ty::VOID, n);
        let arms = b.refs_record(&[then, els]);
        b.emit(Tag::If, yes.0, arms, Ty::VOID, n);
        let body = b.close_block(body, None, Ty::VOID, n);
        b.close_loop(lp, body, Ty::VOID, n);
    }

    /// Hoisting: the `IsUnique` a push in the iteration block needs moves
    /// before the loop, marked hoisted, for a fresh local list, even with a
    /// call in the loop (rule 3's private local). Not when the entry test's
    /// prefix calls something, and not for a parameter's list with a call
    /// in the loop.
    #[test]
    fn a_change_in_a_loop_makes_its_list_unique_before_the_loop() {
        let n = NodeIdx::from_raw(1);
        let run_with = |param: bool, pure_prefix: bool, calls: bool| {
            passes(
                move |b| {
                    let xs = local(b, if param { local_flags::PARAM } else { 0 });
                    if !param {
                        let s = call(b, 7, &[], Ty::STRING);
                        b.set(xs, s, n);
                    }
                    loop_body(
                        b,
                        &|b| b.get(xs, Ty::STRING, n),
                        &|b| {
                            if calls {
                                call(b, 6, &[], Ty::prim(hd_types::Prim::Usize));
                            }
                        },
                        pure_prefix,
                    );
                    None
                },
                Ty::VOID,
            )
        };
        let local_list = run_with(false, true, true);
        assert!(local_list.contains("IsUnique hoisted [$0]"), "{local_list}");
        assert_eq!(local_list.matches("IsUnique").count(), 1, "{local_list}");
        let hoisted = local_list
            .lines()
            .position(|l| l.contains("IsUnique hoisted"))
            .expect("hoisted");
        let lp = local_list
            .lines()
            .position(|l| l.contains(" Loop"))
            .expect("loop");
        assert!(hoisted < lp, "{local_list}");
        let impure = run_with(false, false, false);
        assert!(!impure.contains("hoisted"), "{impure}");
        let param_call = run_with(true, true, true);
        assert!(!param_call.contains("hoisted"), "{param_call}");
        let param = run_with(true, true, false);
        assert!(param.contains("IsUnique hoisted [$0]"), "{param}");
    }

    /// A change through a reference parameter's list hoists as the
    /// referent's place, and its original in-loop check is removed by
    /// that same-place proof. A read-only loop keeps its list stable.
    #[test]
    fn a_list_behind_a_reference_hoists_and_a_read_loop_keeps_its_list() {
        let n = NodeIdx::from_raw(1);
        let us = Ty::prim(hd_types::Prim::Usize);
        let text = passes(
            |b| {
                let r = b.local(LOCAL_REF, Symbol::from_raw(0), local_flags::PARAM, n);
                loop_body(
                    b,
                    &|b| {
                        let rv = b.get(r, LOCAL_REF, n);
                        let word = b.place(&format!("[*%{}]", rv.0).parse().expect("place"));
                        b.emit(Tag::Read, word, ReadMode::Use as u32, Ty::STRING, n)
                    },
                    &|_| {},
                    true,
                );
                None
            },
            Ty::VOID,
        );
        assert!(text.contains("IsUnique hoisted [*$0]"), "{text}");
        assert_eq!(text.matches("IsUnique").count(), 1, "{text}");
        let text = passes(
            |b| {
                let xs = local(b, 0);
                let s = call(b, 7, &[], Ty::STRING);
                b.set(xs, s, n);
                let lp = b.open_loop();
                let body = b.open_block();
                let h = b.get(xs, Ty::STRING, n);
                let i = call(b, 6, &[], us);
                let word = b.place(&format!("[%{} [%{}]]", h.0, i.0).parse().expect("place"));
                b.emit(Tag::Read, word, ReadMode::Use as u32, us, n);
                let body = b.close_block(body, None, Ty::VOID, n);
                b.close_loop(lp, body, Ty::VOID, n);
                None
            },
            Ty::VOID,
        );
        assert!(
            text.contains("stable %") && text.contains(" [$0]"),
            "{text}"
        );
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
        run(&mut body, &Flat, &mut scratch).expect("passes");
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
        let a = b.get(p0, Ty::STRING, n);
        call(&mut b, 8, &[a], Ty::VOID);
        let root = b.close_block(blk, None, Ty::VOID, n);
        let mut body = b.finish(root, &[]).expect("verifies");
        let mut scratch = OwnScratch::default();
        run(&mut body, &Dropping, &mut scratch).expect("passes");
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
                let a = b.get(p0, Ty::STRING, n);
                call(b, 8, &[a], Ty::VOID);
                let c = b.get(p1, Ty::STRING, n);
                call(b, 9, &[c], Ty::VOID);
                None
            },
            Ty::VOID,
        );
        assert_eq!(returns, None);
        assert_eq!(s.map(|s| (s.kept, s.borrows)), Some((0b10, 0b01)));
        let (returns, s) = summarized(|b, _, p1| Some(b.get(p1, Ty::STRING, n)), Ty::STRING);
        assert_eq!((returns, s.and_then(|s| s.returns)), (Some(1), Some(1)));
        let (returns, _) = summarized(
            |b, p0, _| {
                let s = call(b, 7, &[], Ty::STRING);
                b.set(p0, s, n);
                Some(b.get(p0, Ty::STRING, n))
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
            let read = b.get(parameter, ty, n);
            b.set(binding, read, n);
            let value = b.get(binding, ty, n);
            call(&mut b, callee, &[value], Ty::VOID);
            let root = b.close_block(blk, None, Ty::VOID, n);
            let mut body = b.finish(root, &[]).expect("verifies");
            let mut scratch = OwnScratch::default();
            run(&mut body, &Summarizing, &mut scratch).expect("passes");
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
            let v = b.get(p, Ty::STRING, n);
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
            let held = b.get(value, Ty::STRING, n);
            let address = call(&mut b, 11, &[held], Ty::prim(hd_types::Prim::Usize));
            if take_other {
                let other = call(&mut b, 10, &[], Ty::STRING);
                call(&mut b, 13, &[other], Ty::VOID);
            }
            if take_same {
                let taken = b.get(value, Ty::STRING, n);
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

    /// A parameter a push changes stays owned, though no read keeps it:
    /// the change gives up a count of the buffer it replaces. The verifier
    /// rejects such a change of a parameter the body does not own.
    #[test]
    fn a_parameter_changed_in_place_stays_owned() {
        use crate::ir::IntrinsicOp;
        let n = NodeIdx::from_raw(1);
        let mut b = TirBuilder::new(DefId::from_raw(4), BodyKind::Fn);
        let blk = b.open_block();
        let p = b.local(LIST, Symbol::from_raw(0), local_flags::PARAM, n);
        let h = b.get(p, LIST, n);
        let s = call(&mut b, 7, &[], Ty::STRING);
        let rec = b.refs_record(&[h, s]);
        b.emit(
            Tag::Intrinsic,
            IntrinsicOp::ListPush as u32,
            rec,
            Ty::VOID,
            n,
        );
        let root = b.close_block(blk, None, Ty::VOID, n);
        let mut body = b.finish(root, &[]).expect("verifies");
        run(&mut body, &Cx, &mut OwnScratch::default()).expect("passes");
        assert_eq!(verify_owned(&body, &Cx), []);
        assert_eq!(body.exit_drops.len(), 1, "{:?}", body.exit_drops);
        body.exit_drops.clear();
        let errs = verify_owned(&body, &Cx);
        assert!(
            errs.iter()
                .any(|e| e.what.contains("a change in place of $0")),
            "{errs:?}"
        );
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
                super::frame::run(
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
