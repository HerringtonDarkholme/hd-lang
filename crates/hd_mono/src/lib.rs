#![forbid(unsafe_code)]
//! `hd_mono`: monomorphizing collection (`crates/hd_mono/DESIGN.md` §13.1 to §13.3) over
//! `hd_tir::ir` bodies into the `InstanceTable`, with A1 classes and
//! instance keys from `layout`, and trait selection through the solver's
//! `select` plus a head match. Collection records each call's target, each
//! closure's code instance and each trait-value coercion's vtable, so
//! emission never selects again. Reads TIR and interfaces only, never
//! syntax. Bodies of every package (std included) are collected alike.

use hd_types::AdtId;
pub mod defaults;
pub mod dyn_graph;
pub mod effects;
use effects::{Action, Effect};
pub mod facts;
pub mod instance;
pub mod lanes;
pub mod layout;
pub use hd_tir::opaque;
pub mod plan;
pub mod rows;
pub mod scalar;
pub mod work;

use hd_base::SliceSort as _;
use hd_base::{HashMap, HashSet};
use hd_types::ANON_SUM;
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::sync::Arc;

use hd_base::{
    BuildProfile, DefId, Hash128, InstId, NodeIdx, NotImplemented, StableHasher, Stage, StageResult,
};
use hd_tir::ir::{Body, Callee, ChoiceKind, Coercion, SourceAt, Tag};
use hd_types::solver::{
    BodyMemo, ConcreteTraitRef, Declarations, GlobalMemo, ImplRef, ImplUniverseId, Impls, ParamEnv,
    Selection, SolveCx, Solver, TraitRef,
};
use hd_types::{InternPool, ParamRef, Prim, Ty, TyData, TyList};

mod type_depth;
/// Per sub-body, the generic local functions' parameter ranges
/// (`ProgramEnv::local_scopes`).
type LocalScopes = Arc<Vec<Vec<(u32, u32)>>>;

pub use instance::{close_body, instantiate, settled, substitute_body};
pub use type_depth::type_argument_depth;

pub use crate::layout::Sub;
use crate::layout::{
    A1Class, CanonMemo, KeyArg, LayoutEnv, MAX_CHAIN, MAX_DEPTH, canon, instance_key,
};
use crate::plan::{BodyPlan, Planner, Source};

/// What collection reads about the program (the driver implements it over
/// TIR and interfaces).
pub trait ProgramEnv: LayoutEnv {
    /// The run's tables, by which a recording names its ids
    /// (`hd_tir::replay`); `None` records nothing.
    fn names(&self) -> Option<hd_tir::replay::Names<'_>> {
        None
    }

    /// An ordinary std implementation needed by this primitive operation.
    /// Collection follows the implicit call only in a reachable instance,
    /// as rustc's mono collector follows backend-inserted helper calls.
    fn float_operator(&self, op: hd_tir::ir::PrimOp, ty: Ty) -> Option<DefId>;

    /// One collection's saved requests, indexed by instance and body.
    fn effect_store(&self, _root: DefId) -> Option<Box<dyn effects::Store + '_>> {
        None
    }

    fn body(&self, def: DefId) -> Option<&Body>;
    /// Whether `def` has a body ([`ProgramEnv::body`]), asked without
    /// running the passes over it.
    fn has_body(&self, def: DefId) -> bool;
    /// The body whose types and calls collection's analyses read (exact
    /// parameters, permission sharing): a generic item's body as checked,
    /// not owned, since each of its instances is owned on its own
    /// (`ProgramEnv::instance_body`); else [`ProgramEnv::body`]. The passes
    /// add counts and read modes only.
    fn shape_body(&self, def: DefId) -> Option<&Body>;
    /// `def`'s body at `args`, with its types substituted, its impls
    /// rechosen, its facts folded, then, in release, inlined; and owned.
    /// Collection and emission both use it in place of the ordinary body,
    /// and in release its summary decides how the instance takes its
    /// parameters ([`Collected::decide_lending`]). `None` keeps the ordinary body.
    fn instance_body(&self, _def: DefId, _args: TyList) -> StageResult<Option<Arc<Body>>>;
    /// A direct known-slot Facts.find body, owned using the ordinary
    /// instance's parameter convention: `promoted` is its
    /// [`defaults::promoted_mask`], the parameters its callers pass by
    /// value. `None` is a proven missing type.
    fn fact_find_body(
        &self,
        _def: DefId,
        _args: TyList,
        _slot: Option<usize>,
        _promoted: u64,
    ) -> StageResult<Option<facts::Folded>> {
        Ok(None)
    }
    fn is_fact_find(&self, _def: DefId) -> bool {
        false
    }
    fn fact_proof_env(&self) -> Option<&dyn facts::SourceEnv> {
        None
    }
    fn fact_context_body(
        &self,
        _def: DefId,
        _args: TyList,
        _selected: &Body,
        _context: &mut facts::Context<'_>,
    ) -> StageResult<Option<facts::Folded>> {
        Ok(None)
    }
    /// Per sub-body of `def`'s checked body, the type-parameter ranges of
    /// the generic local functions it stands in
    /// (`hd_tir::ir::local_function_scopes`); empty with no body.
    fn local_scopes(&self, _def: DefId) -> Vec<Vec<(u32, u32)>>;
    /// Release (#1118): the exclusive copy of `def`'s instance at `args`,
    /// which borrows through the parameters in its mask across calls that
    /// may write, and which a call may run where
    /// `hd_tir::own::exclusive_call` holds.
    fn exclusive_body(&self, _def: DefId, _args: TyList) -> Option<(u64, Arc<Body>)>;
    /// Release (#1151): `def`'s promoted copy at `args`, which takes the
    /// `&T` parameters in its nonzero mask by value (`hd_tir::own::promote`).
    /// With `exclusive`, the promoted copy of `def`'s exclusive copy
    /// ([`ProgramEnv::exclusive_body`]). Only the parameters in `want.0`
    /// may be taken by value (`hd_tir::own::promote::promotable_args_in`), and one whose referent
    /// is counted only in `want.1` (`held_args`).
    fn promoted_body(
        &self,
        _def: DefId,
        _args: TyList,
        _exclusive: bool,
        _want: (u64, u64),
    ) -> Option<(u64, Arc<Body>)>;
    /// Codegen-only result facts. The driver decodes the raw checked body,
    /// without recursively entering its ownership once-cell.
    fn opaque_result(
        &self,
        _pool: &InternPool,
        _owner: DefId,
        _site: u32,
    ) -> Option<opaque::HiddenResult>;
    /// The declaring trait when an opaque result belongs to a trait method.
    fn opaque_trait(&self, _method: DefId) -> Option<DefId>;
    /// Per type parameter of the item itself: has a bound (A1, `crates/hd_mono/DESIGN.md`
    /// §13.2: exact).
    fn bounded(&self, def: DefId) -> Option<Vec<bool>>;
    /// Whether a method has a `where` bound on its owner's parameters,
    /// which keeps it off a vtable (`trait.dyn.member.where`).
    fn where_bounded(&self, _def: DefId) -> bool;
    /// Per instance argument: is a row parameter (`$R`), including owner
    /// arguments. A trait owner's implicit `Self` is not a row parameter.
    fn generic_rows(&self, def: DefId) -> Vec<bool>;
    /// The declared result type.
    fn ret(&self, def: DefId) -> Option<Ty>;
    /// The declared parameter types (`self` first for a method).
    fn params(&self, def: DefId) -> Option<Vec<Ty>>;
    /// Source parameter names (`self` first), when declaration metadata exists.
    fn parameter_names(&self, _def: DefId) -> Option<Vec<String>>;

    /// Whether the function suspends (`fn f!`).
    fn suspends(&self, def: DefId) -> bool;
    /// Whether the selected parameter representation uses the owned cold ABI.
    fn cold_transfers(&self, def: DefId, ty: Ty) -> bool;
    /// The ownership pipeline's value-parameter decision. Codegen only lowers
    /// the recorded convention to the concrete count walk.
    fn parameter_mode(&self, ty: Ty, function: bool) -> hd_tir::own::ParameterMode;
    /// TIR's single function-value input convention; codegen only lowers
    /// its count ownership to concrete physical walks.
    fn function_input(&self, ty: Ty) -> hd_tir::own::FunctionInput;
    /// Whether a function reference uses an owned call-body adapter for
    /// its target's selected cold convention.
    fn cold_transfer_adapter(&self, def: DefId) -> bool {
        self.suspends(def)
            && self
                .params(def)
                .is_some_and(|ts| ts.into_iter().any(|t| self.cold_transfers(def, t)))
    }
    /// A selected convention needs a normal owned call body to perform
    /// ownership cleanup that a raw argument-count bridge cannot express.
    fn transfer_adapter(&self, def: DefId, args: TyList) -> bool;
    /// Whether the function is a method with an `&self` or `&mut self`
    /// receiver, as whether that receiver is mutable.
    fn local_ref_receiver(&self, def: DefId) -> Option<bool>;
    /// Whether the function is marked `@cold`: each direct call of it goes
    /// through the function table (`annot.inline.cold`).
    fn cold(&self, _def: DefId) -> bool;
    /// Whether the function is marked `@inline(.Never)` or `@cold`: no
    /// build copies its body into a caller (`annot.inline.never`), the
    /// link's leaf and forwarder folds included.
    fn never_inline(&self, def: DefId) -> bool;
    /// The requirement keys of an instance's row, each the whole trait
    /// value type with its substituted arguments and bindings (`crates/hd_mono/DESIGN.md`
    /// §13.18), in key order (`key_order`, §12.4): the declared keys, and
    /// the keys of each row parameter's argument, so providers are passed
    /// per instance.
    fn row_keys(&self, def: DefId, args: TyList) -> Vec<Ty>;
    /// A method's owner (impl, trait, or the data type or enum that owns
    /// its declaration `Structure`'s generated methods) and how many of
    /// the instance's arguments are the owner's: an impl's or a type's
    /// parameters, or a trait's `Self` and parameters.
    fn parent(&self, def: DefId) -> Option<(DefId, usize)>;
    /// The item whose type parameters `def`'s types name: a default body's
    /// declaring function, method or data type, whose instance arguments
    /// it shares (`crates/hd_mono/DESIGN.md` §13.13); `def` itself for every other item.
    fn generics_owner(&self, def: DefId) -> DefId;
    /// An impl's head: self type, trait arguments, parameter count.
    fn impl_head(&self, impl_: DefId) -> Option<(Ty, TyList, usize)>;
    /// The suspension type `Suspend[T]`, a suspending call's cold value.
    fn suspend_def(&self) -> DefId;
    /// The compiler-known `std.rt.Drop` trait and its one method. `None`
    /// lets a partial environment omit std's runtime declaration.
    fn drop_items(&self) -> Option<(DefId, DefId)>;
    /// `std.core.copy_clone`, the `clone` of a `Copy` type that no `Clone`
    /// impl names (`ref.clone.copy`); `DefId::NONE` in a partial
    /// environment.
    fn copy_clone(&self) -> DefId {
        DefId::NONE
    }
    /// Whether `impl_` is a `@derive` implementation on a nominal
    /// newtype: its methods forward to the base type's implementation,
    /// so with erased newtypes calls use the base method directly and
    /// no adapter instance is collected.
    fn is_derived_newtype_impl(&self, impl_: DefId) -> bool;
    /// The method of `impl_` that implements the trait method `method`.
    fn impl_method(&self, impl_: DefId, method: DefId) -> Option<DefId>;
    /// A trait's own methods, in declaration order (the vtable shape),
    /// without compiler-intrinsic members and the associated functions,
    /// which a trait value cannot dispatch (trait.dyn.member.assoc-function).
    fn trait_methods(&self, trait_: DefId) -> Vec<DefId>;
    /// A trait's own parameter count, `Self` excluded.
    fn trait_arity(&self, trait_: DefId) -> usize;
    /// The associated types a trait itself declares.
    fn trait_assocs(&self, trait_: DefId) -> Vec<DefId>;
    /// The compiler's lowering key of a body-less std function
    /// (`@intrinsic("key")`, or a compiler-supplied item by name).
    fn intrinsic(&self, def: DefId) -> Option<String>;
    /// Whether intrinsic `key` lowers to a host operation whose arguments
    /// leave hd and whose result (a `Suspend[T]`'s `T`) enters it through
    /// their boundary codecs (`hd_resolve::intrinsics::crosses_host`).
    fn host_intrinsic(&self, _key: &str) -> bool {
        false
    }
    /// The operation resolved at a compiler-supplied declaration.
    fn builtin(&self, _def: DefId) -> Option<hd_base::BuiltinOp> {
        None
    }
    /// Shared-reference arguments read at a bodyless builtin call. A zero
    /// mask is a value-only operation. Other calls have no such guarantee.
    fn builtin_reads(&self, _def: DefId) -> Option<u64> {
        None
    }

    /// Resolve only the declaration already selected by the checker or
    /// instantiation. An open bound or a default body remains an ordinary call.
    fn call_reads(&self, callee: &Callee) -> Option<u64> {
        let def = match *callee {
            Callee::Item { def, .. } => def,
            Callee::TraitMethod {
                method,
                choice: (ChoiceKind::Builtin, _),
                ..
            } => method,
            Callee::TraitMethod {
                method,
                choice: (ChoiceKind::Impl, owner),
                ..
            } => self.impl_method(DefId::from_raw(owner), method)?,
            Callee::TraitMethod { .. } => return None,
        };
        self.builtin_reads(def)
    }

    /// The std items a host boundary calls: the host codecs of a
    /// private-field type and the handle reference wrapper.
    fn host_items(&self) -> HostItems;
    /// The sequences the parameters of C-bound method `def` lend through
    /// `AsSpan`, by parameter index with their element types, as the
    /// checker resolved them (`module.host.package.c-references`).
    fn c_spans(&self, _def: DefId) -> Vec<(u16, Ty)> {
        Vec::new()
    }
    /// Public HD capability -> internal wire trait and ordinary generic
    /// library adapter. Rich message state never crosses a host boundary.
    fn host_bridge(&self, _key: Ty) -> Option<HostBridge>;
    /// The wire format of a root provider or a returned handle.
    fn host_boundary(&self, def: DefId, handle: bool) -> HostBoundary;

    /// Data fields, for the struct types a program needs.
    fn data_fields(&self, def: DefId) -> Option<Vec<Ty>>;
    /// The names of `def`'s data fields, in [`ProgramEnv::data_fields`]'
    /// order, for development tools that name a value's parts
    /// (`hd_layout::value_paths`); `None` when unknown.
    fn data_field_names(&self, _def: DefId) -> Option<Vec<String>>;
    /// Variant and payload field names in `LayoutEnv::enum_variants` order,
    /// for generated host interfaces. `None` when names are unavailable.
    fn enum_variant_names(&self, _def: DefId) -> Option<Vec<(String, Vec<String>)>>;
    /// Whether `def` is a `struct` declaration: a value whose copies copy
    /// the collections it holds (`crates/hd_wasm/DESIGN.md` §15.2,
    /// "Collection values").
    fn is_struct(&self, def: DefId) -> bool;
    /// Whether a data type has a field that is not `pub`: its value crosses
    /// a boundary only through its `Serialize` and `Deserialize`
    /// (`module.boundary.out`, `module.boundary.in`). A newtype's inner
    /// value has no visibility.
    fn has_private_field(&self, def: DefId) -> bool;
    fn path_hash(&self, def: DefId) -> Hash128;
    /// A declaration's printable name in a `TypeId` (trait.typeid.name.*):
    /// a prelude name as written, any other declaration by its absolute
    /// qualified name.
    fn type_name(&self, def: DefId) -> String;
    /// The source declaration name, without its package or module path.
    fn source_type_name(&self, def: DefId) -> String;

    /// The same declaration as it prints (trait.typeid.name.*): a package
    /// root by its manifest name, a single-file program's by nothing.
    fn printed_name(&self, def: DefId) -> String;
    /// The item's stable path, for diagnostics.
    fn describe(&self, def: DefId) -> String;
    /// The source position of a checked body's instruction, in the
    /// module that holds the body's source ([`SourceAt`]). A node of
    /// `NodeIdx::NONE` asks for the item's declaration anchor, when one
    /// is available.
    fn source_span(&self, at: SourceAt) -> Option<hd_base::Span>;
    /// Whether the instruction's source belongs to the toolchain's std
    /// package (a derive instance uses its template method's source).
    /// Partial environments without std keep their ordinary source sites.
    fn source_is_std(&self, _at: SourceAt) -> bool {
        false
    }
    /// The text of a string const argument (`hd_types::ConstValue::Str`).
    fn const_text(&self, p: hd_base::PathId) -> String;
    /// Where selection reads impls: owner lookup over the whole program's
    /// units (`crates/hd_check/DESIGN.md` (trait solver) §3.2, §8.3), the program being the impl
    /// universe.
    fn impls(&self) -> Impls<'_>;
    /// The program's impl universe and the run's proof memo, which
    /// selection shares with checking (`crates/hd_check/DESIGN.md` (trait solver) §7.1).
    fn solving(&self) -> (ImplUniverseId, &GlobalMemo);
    /// Where an impl's row lives.
    fn impl_row(&self, impl_: DefId) -> Option<ImplRef>;
    /// The declarations the solver's compiler-supplied rows read
    /// (`crates/hd_check/DESIGN.md` (trait solver) §3.9), so selection answers sealed traits as
    /// checking does.
    fn decls(&self) -> &dyn Declarations;
    /// The body of a compiler-supplied impl's method at a concrete self
    /// type, when the compiler generates one in TIR (a tuple's
    /// `Structure`, `crates/hd_mono/DESIGN.md` §13.6): its signature is the trait
    /// method's with `Self` replaced, so its instance's arguments are the
    /// self type, then the trait's and the method's own. `None` when
    /// emission lowers the method itself (`crates/hd_check/DESIGN.md` (trait solver) §3.9).
    /// The requested body first, followed by the cached helper bodies it calls.
    fn supplied_body(&self, method: DefId, self_ty: Ty) -> StageResult<Option<Vec<Body>>>;
    /// The body of one of the selection functions the compiler supplies per
    /// concrete argument (`dbg_printer[ty]`, `debug_texts[args]`; spec/lang/10-modules.md
    /// "Debug Printing"; `wire_put[ty]`, `wire_take[ty]`, `module.remote.codec`;
    /// `remote[ty]`, `serve[ty]`, `build_id[]`, `module.remote.stub`;
    /// `unique[ty]`, `fn.crossing.mode.unique`; `is_copy[ty]`,
    /// `module.rt.ptr.is-copy`).
    /// `holds`: `ty` meets the trait the key asks about, `Debug` for
    /// `dbg_printer` and `Copy` for `is_copy`; `false` for any other key.
    fn dbg_body(&self, item: DefId, key: &str, ty: Ty, holds: bool) -> StageResult<Body>;
    /// `body`, which collection built (a function reference's call body,
    /// [`adapter_call_body`]), after the ownership passes, as the driver
    /// runs them over every body it supplies.
    fn own_generated(&self, body: Body) -> StageResult<Body>;
    /// Bit k: `item`'s instance at `args` receives its value parameter k
    /// (the receiver first) lent, as its release summary said when its
    /// component finished, which the inliner reads before collection.
    /// Only the optimized pipeline's release summaries set one
    /// (`crates/hd_opt/DESIGN.md` §9).
    fn lends(&self, _item: DefId, _args: TyList) -> u64;
    /// The checked body forwards only this parameter to its result. A
    /// structural fact, independent of ownership-summary processing order.
    fn pass_through_parameter(&self, item: DefId) -> Option<u8>;
    /// That pass-through's concrete layout can support a borrowed result:
    /// count-bearing Copy data with no Drop and a materialized body.
    /// This fact alone does not change a call's result convention.
    fn return_loan_parameter(&self, item: DefId, args: TyList) -> Option<u8>;
    /// Whether `self_ty` is std's `Stub` and `trait_` a remote trait, which
    /// the stub answers with generated methods (`module.remote.stub`).
    fn stub_answers(&self, trait_: DefId, self_ty: Ty) -> bool;
    /// `std.format.Debug`, whose printer is preferred by `dbg_printer`.
    fn debug_trait(&self) -> DefId;
    /// `std.remote`'s `crossing_number`, `crossing_run` and `worker_serve`,
    /// and `Wire` (`fn.crossing.lift`); `None` without `std.remote`.
    fn crossing_items(&self) -> Option<(DefId, DefId, DefId, DefId)>;
    /// `crossing_run`'s body over the lifted literals that do not suspend:
    /// `arms[n]` is the function type of the one numbered `n`, or `None`
    /// for one no worker runs (`hd_structure::remote`).
    fn crossing_run_body(&self, _item: DefId, _arms: &[Option<Ty>]) -> StageResult<Body>;
    /// `std.remote`'s `step_pick` and `step_serve`: a step instance's
    /// dispatcher and root (`std-remote.steps.serve`); `None` without them.
    fn step_items(&self) -> Option<(DefId, DefId)>;
    /// `step_pick`'s body over the lifted literals that suspend, as
    /// [`ProgramEnv::crossing_run_body`]'s over those that do not.
    fn step_pick_body(&self, _item: DefId, _arms: &[Option<Ty>]) -> StageResult<Body>;
    /// The private `by Structure` templates (`DbgStructural`,
    /// `WireStructural`), one row per method: the template's method, the
    /// trait's method and the trait; then the `Structure` trait, whose
    /// calls in those methods are the compiler's walk. No public
    /// conformance is added.
    fn private_templates(&self) -> (&[(DefId, DefId, DefId)], DefId);

    /// The build's profile (`cli.profile.*`), which decides whether
    /// emitted integer arithmetic checks overflow and shift counts.
    fn build_profile(&self) -> BuildProfile;
}

/// The A1 class `REF` as a type argument: a reserved canonical
/// placeholder (`hd_types::CANON_MARKERS`), which never occurs in a
/// concrete instance otherwise.
const CLASS_REF: u32 = hd_types::CANON_MARKERS;

#[must_use]
pub fn class_ref(pool: &InternPool) -> Ty {
    pool.intern_ty(&TyData::Canon(CLASS_REF))
}

#[must_use]
pub fn is_class_ref(pool: &InternPool, t: Ty) -> bool {
    pool.get(t) == TyData::Canon(CLASS_REF)
}

/// Whether `t` is a trait value, readonly or `mut`.
pub fn is_trait_value(pool: &InternPool, t: Ty) -> bool {
    matches!(pool.get(t), TyData::TraitValue { .. })
}

/// Whether a call of `method`, a member of trait `trait_` that dispatches
/// through a trait value's table at `Self = self_ty`
/// ([`dispatches_through_table`]), runs its default body at `self_ty`
/// instead: a member with no table slot (`trait.dyn.bound.reference`), or
/// a by-value `self` member at a trait value reference, which cannot move
/// the object out from behind the reference (`trait.dyn.ref.by-value-self`).
/// `Iterator::count` at `&mut dyn Iterator[T]` counts through the
/// reference, as the blanket `impl Iterator for &mut I` does.
pub fn runs_at_reference(
    pool: &InternPool,
    env: &dyn ProgramEnv,
    self_ty: Ty,
    trait_: DefId,
    method: DefId,
) -> bool {
    let by_value = || {
        env.params(method)
            .and_then(|ps| ps.first().copied())
            .is_some_and(|t| !matches!(pool.get(t), TyData::Ref { .. }))
    };
    !slot_methods(env, trait_).contains(&method)
        || (matches!(pool.get(self_ty), TyData::Ref { .. }) && by_value())
}

/// Whether a call of a member of trait `trait_` at `Self = self_ty` goes
/// through a trait value's table (`trait.dyn.bound.reference-dispatch`):
/// `self_ty` is a trait value, or a reference to one whose trait is
/// `trait_` or reaches it through supertraits. A reference whose trait
/// does not reach `trait_` implements it itself, as every `*dyn Tr`
/// implements `Clone` by copy (`ref.clone.copy`). One walk over the
/// supertraits, each once.
pub fn dispatches_through_table(
    pool: &InternPool,
    env: &dyn ProgramEnv,
    self_ty: Ty,
    trait_: DefId,
) -> bool {
    let def = match pool.get(self_ty) {
        TyData::TraitValue { .. } => return true,
        TyData::Ref { inner, .. } => match pool.get(inner) {
            TyData::TraitValue { def, .. } => def,
            _ => return false,
        },
        _ => return false,
    };
    let mut stack = vec![def];
    let mut seen = hd_base::HashSet::default();
    while let Some(t) = stack.pop() {
        if t == trait_ {
            return true;
        }
        if seen.insert(t) {
            // A supertrait is a trait value type `dyn Parent[...]`.
            stack.extend(
                env.decls()
                    .supertraits(t)
                    .iter()
                    .filter_map(|&p| match pool.get(p) {
                        TyData::TraitValue { def, .. } => Some(def),
                        _ => None,
                    }),
            );
        }
    }
    false
}

/// How a call is lowered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TargetKind {
    /// A direct call of a collected instance.
    Instance,
    /// A compiler lowering of a body-less std function, by intrinsic key.
    Intrinsic(String),
    /// A body-less method of a built-in family (`impl[N < Num] Display for
    /// N`), or a method of a sealed trait's compiler-supplied impl
    /// (`Inspectable.runtime_type`, `crates/hd_check/DESIGN.md` (trait solver) §3.9):
    /// the method at a concrete self type.
    Builtin {
        self_ty: Ty,
        op: Option<hd_base::BuiltinOp>,
    },
}

/// Where one call goes: the callee instance's key, its item, arguments and
/// result type under its own arguments (an erased result is cast back at
/// the caller).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallTarget {
    pub key: Hash128,
    pub item: DefId,
    pub args: TyList,
    pub ret: Ty,
    pub kind: TargetKind,
    /// Bit k: the call passes its value argument k lent, with no count,
    /// as Swift SIL's `@guaranteed` apply operand. Decided once, after the
    /// whole-program pass ([`Collected::decide_lending`]); zero until then.
    pub lends: u64,
}

/// A row's requirement keys in key order (`crates/hd_mono/DESIGN.md` §12.4, §13.18): the
/// trait value types among `keys`, sorted by their content hash
/// (`layout::canon`) and each once, so a caller and its callee agree on
/// the order without comparing run-local type numbers. `Repo[User]` and
/// `Repo[Post]` are two keys.
pub fn key_order(
    pool: &InternPool,
    path_hash: &dyn Fn(DefId) -> Hash128,
    keys: impl IntoIterator<Item = Ty>,
) -> Vec<Ty> {
    let mut memo = CanonMemo::default();
    let mut keyed: Vec<(Hash128, Ty)> = keys
        .into_iter()
        .filter(|k| matches!(pool.get(*k), TyData::TraitValue { .. }))
        .map(|k| (canon(pool, path_hash, &mut memo, k), k))
        .collect();
    keyed.sort_stable_by_key(|p| p.0);
    keyed.dedup_by_key(|p| p.0);
    keyed.into_iter().map(|p| p.1).collect()
}

/// What collection recorded for one instruction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Call(CallTarget),
    /// The existing crossing-number helper, with its first scalar argument
    /// resolved from the lifted code's full instance key. The remaining
    /// arguments keep the ordinary call's ownership and ABI.
    CrossingNumber {
        call: CallTarget,
        number: u64,
    },
    /// An omitted argument's default body (`crates/hd_mono/DESIGN.md` §13.13): its
    /// instance, and whether the body makes a call, so emission brackets
    /// it with the forbidden-context counter (§12.3).
    Default {
        call: CallTarget,
        bracket: bool,
        /// The body returns a local reference to a new object of its own
        /// (`&mut []`, `ref.expr.allocate`), which the reference took:
        /// the caller releases that object after the call.
        owned: bool,
    },
    /// An omitted argument whose default body is one scalar constant, such
    /// as `retries: i32 = 3`: the constant's bits, inlined at the call
    /// with no default body instance (§13.13).
    ConstDefault(u64),
    /// A coercion to a trait value: its vtable's targets.
    VTable(VTableId),
    /// A trait method call at a trait-value receiver: it dispatches
    /// through the receiver's table (`crates/hd_mono/DESIGN.md` §13.5,
    /// trait.dyn.bound.reference-dispatch), so collection pushes nothing.
    Dyn,
    /// A closure's code instance.
    Closure(Hash128),
    /// At a `CallValue` its body's plan makes direct (`plan`, rule 1): the
    /// callee is a known closure, whose code instance this is
    /// (`crates/hd_opt/DESIGN.md` (known closure calls), options A1 and A2). Emission calls it directly,
    /// the value passed as the environment, instead of reading the code
    /// field.
    KnownClosure(Hash128),
    /// An instruction under a `threads_reachable()` guard that does not
    /// run in this program (`module.rt.thread.reachable`): it is not
    /// built, so it calls nothing and nothing is collected for it.
    Dead,
}

/// A node in [`Collected::vtables`]. IDs avoid recursive clone, comparison
/// and drop of a deep graph, as well as duplicated diamond ancestors.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VTableId(pub usize);

/// One concrete instantiated trait's vtable (`crates/hd_mono/DESIGN.md`
/// §13.5, §13.16). Direct-parent order and the runtime ABI are unchanged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VTable {
    pub trait_: DefId,
    /// Per method of [`slot_methods`], its target, or `None` for one that
    /// keeps no slot ([`Collected::slots`]): collection never resolves it.
    pub slots: Vec<Option<CallTarget>>,
    /// Per method of [`slot_methods`], how its adapter hands the payload
    /// to the target.
    pub recv: Vec<SlotRecv>,
    pub parents: Vec<VTableId>,
    /// Own slot representations and ordered parent digests, computed once.
    /// Never replay a parent's hash stream once per inheritance path.
    digest: Hash128,
}

/// How a vtable slot's adapter passes the trait value's payload to the
/// slot's target (`crates/hd_wasm/DESIGN.md` §15.2, "Trait value
/// references").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotRecv {
    /// The payload itself: the concrete value, or, for a payload that is a
    /// reference, the reference a `&self` or `&mut self` target takes.
    Payload,
    /// The payload is a reference (`&T`) and the target takes
    /// the value: the adapter reads the value through the reference first.
    ReadThrough,
}

/// Whether value `v` of `body` reads a place whose last step dereferences
/// a `*mut` (a counted mutable reference), at the instance's types
/// through `s`: the object an exclusive loan of `v` holds. Cost: one step
/// per projection of the place.
fn behind_mut_pointer(
    pool: &InternPool,
    env: &dyn ProgramEnv,
    body: &Body,
    v: u32,
    s: &dyn Fn(Ty) -> Ty,
) -> bool {
    use hd_tir::ir::{PlaceRoot, Proj};
    let Some(i) = hd_tir::ir::Ref(v).as_inst().map(|r| r.0 as usize) else {
        return false;
    };
    let place = (body.tags[i] == Tag::Read)
        .then(|| body.decode_place(body.data[i][0]))
        .flatten();
    let Some(place) = place else {
        return false;
    };
    let Some((Proj::Deref, prefix)) = place.proj.split_last() else {
        return false;
    };
    let mut t = match place.root {
        PlaceRoot::Local(l) => s(body.local_ty[l.idx()]),
        PlaceRoot::Global(_, ty) => s(ty),
        PlaceRoot::Value(r) => match r.as_inst() {
            Some(r) => s(body.ty[r.0 as usize]),
            None => return false,
        },
        PlaceRoot::Ptr(_) => return false,
    };
    for step in prefix {
        let next = match (step, pool.get(t)) {
            (Proj::Deref, TyData::Ref { inner, .. }) => Some(inner),
            (Proj::Field(f), TyData::Adt(AdtId::Declared(def), args)) => env
                .data_fields(def)
                .and_then(|fs| fs.get(*f as usize).copied())
                .map(|ft| subst(pool, env, def, args, ft)),
            (Proj::Field(f), TyData::Adt(AdtId::Product { .. }, args)) => {
                pool.list_items(args).get(*f as usize).copied()
            }
            _ => None,
        };
        let Some(next) = next else {
            return false;
        };
        t = next;
    }
    matches!(
        pool.get(t),
        TyData::Ref {
            mutable: true,
            counted: true,
            ..
        }
    )
}

/// Whether a fresh reference coercion reads an erased referent's data and
/// vtable. Materialized supertrait coercions are handled by the caller.
/// Identity erasure describes the immediate referent, including a reference
/// value; it does not peel through that value to its erased referent.
#[must_use]
pub fn trait_value_widens(pool: &InternPool, env: &dyn ProgramEnv, from: Ty, to: Ty) -> bool {
    let sealed = env.decls().sealed();
    if matches!(pool.get(to), TyData::TraitValue { def, .. }
        if def == sealed.inspectable || def == sealed.any)
    {
        return false;
    }
    let mut value = from;
    while let TyData::Ref { inner, .. } = pool.get(value) {
        value = inner;
    }
    is_trait_value(pool, value)
}

#[derive(Clone, Copy, Debug)]
pub struct HostBridge {
    pub wire: Ty,
    pub adapter: DefId,
}

/// Only profiles and package hosts use private-field codecs. Built-in
/// ABI rows lower the fields directly (`hd_wasm::boundary::of_at`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HostBoundary {
    Abi,
    Profile,
    Package,
}

#[derive(Clone, Copy)]
enum BoundaryRoot {
    Provider,
    Handle(HostBoundary),
    Super(HostBoundary),
}

/// The std items a host boundary calls (`module.boundary.serialize.exact`,
/// `.deserialize.exact`): `std.host`'s codecs, `&T -> string` out of hd and
/// `string -> T` into it, for a profile's own host and for a package host,
/// and `std.rt.host_provider`, which puts a host handle that enters hd as a
/// trait value reference behind a new object (`BoundaryCodecs::handle_ref`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostItems {
    pub encode: DefId,
    pub decode: DefId,
    pub package_encode: DefId,
    pub package_decode: DefId,
    pub host_provider: DefId,
    /// The trait items a sequence or a map crosses through
    /// ([`SeqCodec`], [`TableCodec`]).
    pub boundary: hd_types::BoundaryItems,
}

/// The host codec instances of one private-field boundary type, by
/// crossing direction (`module.boundary.direction`): `encode` for a value
/// leaving hd, `decode` for one entering it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BoundaryCodecs {
    pub package_encode: Option<Hash128>,
    pub package_decode: Option<Hash128>,
    pub encode: Option<Hash128>,
    pub decode: Option<Hash128>,
    /// For a trait value reference `&mut dyn H` to a host handle entering
    /// hd, as `Net.connect!` returns (`std-net.handles.ref`): the
    /// `std.rt.host_provider` instance at `dyn H`, which puts the handle's
    /// trait value behind a new object (`crates/hd_wasm/DESIGN.md` §15.2).
    pub handle_ref: Option<Hash128>,
    /// For a sequence that crosses through its traits
    /// (`module.boundary.sequence`): the instances its codecs call.
    pub seq: Option<SeqCodec>,
    /// For a map that crosses through its traits
    /// (`module.boundary.map-traits`): the instances its codecs call.
    pub table: Option<TableCodec>,
}

/// A sequence `C` with elements `elem` at the host boundary. Its encoder
/// reads `span_len()` elements at `span_base()` (`std.rt.AsSpan`); its
/// decoder decodes the elements into a scratch `room`, makes them a
/// `run_of_room`, and moves the run into `literal_with_capacity(n)` with
/// one `literal_extend_run` (`std.iter.FromListLiteral`), so no element
/// passes through a call of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeqCodec {
    pub elem: Ty,
    /// Out of hd: `span_base` and `span_len`, each taking `&C`.
    pub span: Option<[CallTarget; 2]>,
    /// Into hd: `room`, `run_of_room[elem]`, `literal_with_capacity` and
    /// `literal_extend_run`.
    pub build: Option<[CallTarget; 4]>,
}

/// A map `C` with keys `key` and values `value` at the host boundary. Its
/// encoder walks the cursor of `&C` (`Iterable[(&K, &V)]`), whose length
/// (`ExactSizeIterator`) it writes first; its decoder makes
/// `literal_with_capacity(n)` and calls `literal_insert` per entry
/// (`std.iter.FromMapLiteral`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableCodec {
    pub key: Ty,
    pub value: Ty,
    /// Out of hd: the cursor type, the `next` result type `(&K, &V)?`, and
    /// `iter` of `&C`, `len` and `next` of the cursor.
    pub walk: Option<(Ty, Ty, [CallTarget; 3])>,
    /// Into hd: `literal_with_capacity` and `literal_insert`.
    pub build: Option<[CallTarget; 2]>,
}

/// The host codecs of the private-field types in the entry rows'
/// provider signatures, by type.
pub type BoundaryMap = HashMap<Ty, BoundaryCodecs>;

/// The output of `Collect` (`crates/hd_mono/DESIGN.md` §11.3).
#[derive(Debug, Default)]
pub struct Collected {
    pub table: InstanceTable,
    /// Per instance: each instruction's target.
    pub calls: Vec<HashMap<u32, Target>>,
    /// Shared concrete vtable DAG, in postorder. Parent IDs always precede
    /// their child, so emission, hashing and destruction need no recursion.
    pub vtables: Vec<VTable>,
    /// Traits whose tables can come from a host provider or returned handle.
    /// Recorded by the existing boundary walk, including supertraits.
    pub host_traits: HashSet<DefId>,
    /// The called default bodies a host handle's table may link, at `Self`
    /// = the handle's trait value, by method and that trait value
    /// (`Cx::note_host_defaults`).
    pub host_defaults: HashMap<(DefId, Ty), CallTarget>,
    /// Per instance: the hash of what its code reads besides its own TIR:
    /// callees' representation summaries and signatures (walking skeleton,
    /// SK-3) and the layouts of its types; each code key holds it.
    pub callee_reps: Vec<Hash128>,
    /// Data types the program builds or reads.
    pub data: BTreeSet<DefIdOrd>,
    /// The init bodies' instances, in initialization order.
    pub inits: Vec<Hash128>,
    /// The extra roots' instances, in the order the caller gave them.
    pub extra: Vec<Hash128>,
    /// The compiler-supplied methods' bodies (`ProgramEnv::supplied_body`)
    /// the program reaches, by `(trait method, self type)`.
    pub supplied: HashMap<(DefId, Ty), Arc<Body>>,
    /// Bodies whose constant defaults were folded before collection.
    pub instance_bodies: HashMap<InstId, Arc<Body>>,
    /// The host codecs of the private-field types in the entry rows'
    /// provider signatures, which the host boundary calls instead of
    /// reading private fields directly.
    pub boundary: BoundaryMap,
    /// The trait methods that scanned code calls through a trait value
    /// ([`Target::Dyn`], a function reference's adapter included).
    pub dyn_methods: HashSet<DefId>,
    /// Whether every method with a slot keeps it ([`Collected::slots`]):
    /// a REPL session's, whose later inputs call the tables built earlier.
    pub all_slots: bool,
    /// Per instance, the slot facts its code reads besides its own TIR
    /// (`Cx::fold_slot_facts`), also folded into its `callee_reps`: the
    /// kept slots of each trait whose table layout it may read, and the
    /// final digest of each table it builds. Zero for one that reads none.
    pub slot_facts: Vec<Hash128>,
    /// Concrete data types whose release glue first calls their
    /// `std.rt.Drop.drop` implementation, by type and instance key.
    pub drop_glue: HashMap<Ty, Hash128>,
    /// A program that sends a crossing to a worker: `std.remote.worker_serve`
    /// and its instance, which a worker instance runs (`hd.worker`).
    pub worker: Option<(DefId, Hash128)>,
    /// A program that runs steps in instances of their own:
    /// `std.remote.step_serve` and its instance at the open row, whose
    /// context the entry's providers fill (`hd.step`,
    /// `std-remote.steps.serve`).
    pub step: Option<(DefId, Hash128)>,
    /// A program that starts threads (`thread_spawn`): its heap is shared
    /// (`module.rt.thread.heap`).
    pub threads: bool,
}

impl Collected {
    /// The TIR of an instance whose item has no body of its own: the
    /// compiler-supplied method's, at the instance's self type.
    #[must_use]
    /// `build_id`'s, which has no type argument, is keyed at `void`.
    pub fn supplied_body(&self, pool: &InternPool, item: DefId, args: TyList) -> Option<&Body> {
        let self_ty = (pool.list_items(args).first().copied())
            .or_else(|| (args == TyList::EMPTY).then_some(Ty::VOID))?;
        self.supplied.get(&(item, self_ty)).map(AsRef::as_ref)
    }

    /// Whether the program may call trait method `method` through a trait
    /// value, so a host provider's slot for it needs its host call
    /// (`crates/hd_wasm/DESIGN.md`, host providers).
    #[must_use]
    pub fn calls_dyn(&self, method: DefId) -> bool {
        self.dyn_methods.contains(&method)
    }

    /// The methods of trait `trait_` that keep a slot in this program's
    /// dispatch tables, in slot order: [`slot_methods`] less those no call
    /// site can reach ([`slot_kept`]). Every table of the trait and every
    /// call through one number their slots by this one list.
    #[must_use]
    pub fn slots(&self, env: &dyn ProgramEnv, trait_: DefId) -> Vec<DefId> {
        let mut methods = slot_methods(env, trait_);
        methods.retain(|&m| slot_kept(env, self.all_slots, &self.dyn_methods, trait_, m));
        methods
    }

    /// Decides once how each call passes its arguments and what each
    /// instance receives lent, after the whole-program pass: `lent` gives
    /// what an item's instance at its arguments receives lent, every
    /// [`CallTarget`] collection recorded gets its callee's mask, and
    /// [`InstanceTable::lent`] each instance's own. Swift SIL fixes
    /// `@owned` and `@guaranteed` on each apply operand before `IRGen` the
    /// same way; emission reads only these. Cost: one query per instance
    /// and per recorded target.
    pub fn decide_lending(&mut self, lent: &dyn Fn(DefId, TyList) -> u64) {
        let t = &mut self.table;
        t.lent = (0..t.item.len())
            .map(|k| lent(t.item[k], t.args[k]))
            .collect();
        self.each_target(&mut |ct| ct.lends = lent(ct.item, ct.args));
    }

    /// Runs `f` on every call target collection recorded.
    fn each_target(&mut self, f: &mut dyn FnMut(&mut CallTarget)) {
        for calls in &mut self.calls {
            for target in calls.values_mut() {
                match target {
                    Target::Call(ct)
                    | Target::CrossingNumber { call: ct, .. }
                    | Target::Default { call: ct, .. } => f(ct),
                    Target::ConstDefault(_)
                    | Target::VTable(_)
                    | Target::Dyn
                    | Target::Closure(_)
                    | Target::KnownClosure(_)
                    | Target::Dead => {}
                }
            }
        }
        for v in &mut self.vtables {
            v.slots.iter_mut().flatten().for_each(&mut *f);
        }
        self.host_defaults.values_mut().for_each(&mut *f);
        for codecs in self.boundary.values_mut() {
            if let Some(seq) = &mut codecs.seq {
                seq.span.iter_mut().flatten().for_each(&mut *f);
                seq.build.iter_mut().flatten().for_each(&mut *f);
            }
            if let Some(table) = &mut codecs.table {
                table
                    .walk
                    .iter_mut()
                    .flat_map(|w| &mut w.2)
                    .for_each(&mut *f);
                table.build.iter_mut().flatten().for_each(&mut *f);
            }
        }
    }
}

/// Whether method `m` of trait `trait_`, one of [`slot_methods`], keeps
/// its slot in a program whose trait-value calls name the methods
/// `called`. A call through a trait value ([`Target::Dyn`]) is what reads
/// a slot, so a method that no such call names has none, and no
/// implementation of it is collected for a table. Kept besides: every
/// slot when `all` (a REPL session, whose later inputs call the tables
/// earlier inputs built), and every slot of a compiler-supplied trait,
/// whose `runtime_type` slot the `runtime_type` and downcast intrinsics
/// read with no call site (`trait.inspect.dynamic`).
#[must_use]
pub fn slot_kept(
    env: &dyn ProgramEnv,
    all: bool,
    called: &HashSet<DefId>,
    trait_: DefId,
    m: DefId,
) -> bool {
    all || called.contains(&m) || env.decls().sealed().supplies(trait_)
}

pub use layout::InstanceTable;
pub use rows::{
    arg_is_open, declared_row_keys, has_row_params, open_row, row_args_open, row_is_open,
    row_param_keys, rowless, slot_methods,
};

/// A `DefId` ordered by its stable path hash, never by run ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DefIdOrd(pub Hash128, pub u32);

/// Substitutes an instance's arguments for its item's parameters: the
/// owner's (impl or trait) first, then the item's own. A projection whose
/// base becomes concrete resolves to the impl's binding (`crates/hd_mono/DESIGN.md` §13).
#[must_use]
pub fn subst(pool: &InternPool, env: &dyn ProgramEnv, item: DefId, args: TyList, t: Ty) -> Ty {
    close(pool, env, substitute(pool, env, item, args, t))
}

/// A substituted type `s` with its opaque results opened and its
/// projections normalized, as [`subst`] leaves them.
#[must_use]
pub fn close(pool: &InternPool, env: &dyn ProgramEnv, s: Ty) -> Ty {
    let s = reveal(pool, env, s).unwrap_or(Ty::POISON);
    if pool.has_assoc(s) {
        // An impl's binding may name a function type with a dependency map.
        let types = pool.types();
        // Checked instances have proven the bounds that declare every
        // projection (`trait.assoc.projection`), including their binding
        // depth. Invalid TIR stays poison, as for a failed opaque reveal;
        // never pass an unnormalized projection on as a concrete type.
        let n = hd_types::solver::normalize_concrete(types, env.impls(), s).unwrap_or(Ty::POISON);
        types.erase_fn_deps(n)
    } else {
        s
    }
}

/// `t` with every opaque result in it replaced by its hidden type, as
/// [`subst`] opens them; `None` when one cannot be opened (a trait
/// method's result at a receiver that selects no impl, a cycle).
#[must_use]
pub fn reveal(pool: &InternPool, env: &dyn ProgramEnv, t: Ty) -> Option<Ty> {
    if !pool.has_opaque(t) {
        return Some(t);
    }
    opaque::reveal_with(
        pool,
        t,
        &|owner, site, args| opaque_result(pool, env, owner, site, args),
        &|owner, site| {
            env.opaque_trait(owner)
                .filter(|_| {
                    env.ret(owner)
                        .is_some_and(|ret| opaque::result_at(pool, ret, ret, site).is_some())
                })
                .map_or(0, |trait_| 1 + env.trait_arity(trait_))
        },
    )
    .ok()
}

/// Substitute parameters without opening another hidden-result equation.
/// A trait member's `Self::Out` names the trait's own arguments
/// implicitly; they are filled in from the instance's, as the checker's
/// member instantiation fills them (`with_assoc_args`), so its projection
/// selects the impl of that instantiation, not the first impl at `Self`.
fn substitute(pool: &InternPool, env: &dyn ProgramEnv, item: DefId, args: TyList, t: Ty) -> Ty {
    let item = env.generics_owner(item);
    let a = pool.list_items(args);
    let parent = env.parent(item);
    let n = parent.map_or(0, |p| p.1);
    let t = pool.subst(t, &|p: ParamRef| {
        if p.owner == item {
            a.get(n + p.index as usize).copied()
        } else if parent.is_some_and(|(o, _)| o == p.owner) {
            a.get(p.index as usize).copied()
        } else {
            None
        }
    });
    match parent {
        Some((trait_, _)) if env.impl_head(trait_).is_none() => {
            let arity = env.trait_arity(trait_);
            let trait_args = a.get(1..=arity).unwrap_or_default();
            hd_types::with_assoc_args(pool.types(), t, trait_, pool.list(trait_args))
        }
        _ => t,
    }
}

/// Open the selected implementation's result while keeping checking head-only.
fn opaque_result(
    pool: &InternPool,
    env: &dyn ProgramEnv,
    method: DefId,
    site: u32,
    args: TyList,
) -> Option<opaque::HiddenResult> {
    let Some(trait_) = env.opaque_trait(method) else {
        return env.opaque_result(pool, method, site);
    };
    let declared_result = env.ret(method)?;
    if opaque::result_at(pool, declared_result, declared_result, site).is_none() {
        // Nested named functions in a trait default keep their own occurrence
        // sites; those are body facts, not the trait method's return contract.
        return env.opaque_result(pool, method, site);
    }
    let actual = pool.list_items(args);
    let (&self_ty, rest) = actual.split_first()?;
    let n = env.trait_arity(trait_);
    let trait_args = pool.list(rest.get(..n)?);
    let types = pool.types();
    let (universe, global) = env.solving();
    let penv = ParamEnv::default();
    let mut memo = BodyMemo::default();
    let mut cx = SolveCx {
        pool: types,
        env: &penv,
        universe,
        impls: env.impls(),
        decls: env.decls(),
        body_memo: &mut memo,
        global,
    };
    let Selection::Impl {
        impl_row,
        args: impl_args,
    } = hd_types::solver::TableSolver
        .select(
            &mut cx,
            ConcreteTraitRef(TraitRef {
                trait_,
                self_ty,
                args: trait_args,
            }),
        )
        .ok()?
    else {
        return None;
    };
    let table = env.impls().table(impl_row.module)?;
    let row = impl_row.row as usize;
    let imp = table.def[row];
    let Some(selected) = env.impl_method(imp, method) else {
        // The trait's default body shares its Self/trait/method arguments.
        return env.opaque_result(pool, method, site);
    };
    // Selection's arguments, every impl parameter's; a parameter neither
    // the head nor a `Bind` step fixes is poison.
    let mut selected_args = pool.list_items(impl_args).to_vec();
    if selected_args.contains(&Ty::POISON) {
        return None;
    }
    selected_args.extend_from_slice(&rest[n..]);
    let selected_result = substitute(
        pool,
        env,
        selected,
        pool.list(&selected_args),
        env.ret(selected)?,
    );
    let declared = substitute(pool, env, method, args, env.ret(method)?);
    // The selected signature can use either a concrete return or its own opaque
    // declaration. The latter stays lazy so reveal's cycle guard still applies.
    let result = opaque::result_at(pool, declared, selected_result, site)?;
    Some((args, result))
}

/// The printable name of `t`'s runtime identity (trait.typeid.name.*),
/// which a `TypeId` holds as its key (its printable name is
/// [`printed_type_name`]). Equality of `TypeId`s compares keys
/// (`lib/std/meta.hd`), so the name spells exactly what runtime
/// identity compares (trait.identity.*): each declaration by its qualified
/// name, applied to its arguments; an inner `mut`, never the outer one;
/// `T?` for `Option[T]`. Types are concrete here, aliases expanded.
#[must_use]
pub fn type_name(pool: &InternPool, env: &dyn ProgramEnv, t: Ty) -> String {
    let mut out = String::new();
    name_into(pool, env, false, t, &mut out, usize::MAX);
    out
}

/// The printable name of `t` (trait.typeid.name.*): what `Display` for a
/// `TypeId` prints. It spells `t` as `type_name` does, but each
/// declaration by its printable name, so two types of different identity
/// can print alike.
#[must_use]
pub fn printed_type_name(pool: &InternPool, env: &dyn ProgramEnv, t: Ty) -> String {
    let mut out = String::new();
    name_into(pool, env, true, t, &mut out, usize::MAX);
    out
}

fn def_name(env: &dyn ProgramEnv, printed: bool, def: DefId) -> String {
    if printed {
        env.printed_name(def)
    } else {
        env.type_name(def)
    }
}

/// The longest type a diagnostic prints in full, in bytes; a longer one is
/// cut there and ends in `...`. A type that nests 33 deep can have 2^33
/// leaves (`instantiation-too-deep`, `crates/hd_mono/DESIGN.md` §13.4).
pub const SHOWN_TYPE_MAX: usize = 120;

/// `t` as `type_name` spells it, cut at `SHOWN_TYPE_MAX` bytes: the walk
/// stops there, so its cost is bounded too, however large the type's tree.
#[must_use]
pub fn shown_type(pool: &InternPool, env: &dyn ProgramEnv, t: Ty) -> String {
    let mut out = String::new();
    name_into(pool, env, false, t, &mut out, SHOWN_TYPE_MAX);
    if out.len() > SHOWN_TYPE_MAX {
        let mut cut = SHOWN_TYPE_MAX;
        while !out.is_char_boundary(cut) {
            cut -= 1;
        }
        out.truncate(cut);
        out.push_str("...");
    }
    out
}

/// Spells `t` into `out`, and stops once `out` is longer than `limit`.
fn name_into(
    pool: &InternPool,
    env: &dyn ProgramEnv,
    printed: bool,
    t: Ty,
    out: &mut String,
    limit: usize,
) {
    if out.len() > limit {
        return;
    }
    let list = |l: &[Ty], sep: &str, out: &mut String| {
        for (k, x) in l.iter().enumerate() {
            if out.len() > limit {
                return;
            }
            if k > 0 {
                out.push_str(sep);
            }
            name_into(pool, env, printed, *x, out, limit);
        }
    };
    match pool.get(t) {
        TyData::Opaque { bound, .. } => {
            out.push_str("impl ");
            name_into(pool, env, printed, bound, out, limit);
        }
        // A closure's type is named by its item and sub-body.
        TyData::Closure { item, sub, .. } => {
            out.push_str(&def_name(env, printed, item));
            out.push_str("#closure");
            out.push_str(&sub.to_string());
        }
        TyData::Prim(p) => out.push_str(p.name()),
        TyData::Never => out.push_str("never"),
        // `Option[T]` is spelled `T?` (`types.option.sugar`).
        TyData::Adt(AdtId::Declared(def), args) if def == env.option() => {
            for &inner in pool.list_items(args) {
                name_into(pool, env, printed, inner, out, limit);
            }
            out.push('?');
        }
        TyData::Adt(ANON_SUM, args) => {
            for (index, &member) in pool.list_items(args).iter().enumerate() {
                if index > 0 {
                    out.push_str(" | ");
                }
                let nested = matches!(pool.get(member), TyData::Adt(ANON_SUM, _));
                if nested {
                    out.push('(');
                }
                name_into(pool, env, printed, member, out, limit);
                if nested {
                    out.push(')');
                }
            }
        }
        TyData::Adt(AdtId::Product { rest }, args) => {
            let elems = pool.list_items(args);
            out.push('(');
            for (i, &t) in elems.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                name_into(pool, env, printed, t, out, limit);
                if rest && i + 1 == elems.len() {
                    out.push_str("...");
                }
            }
            out.push(')');
        }
        TyData::Adt(AdtId::Declared(def), args) => {
            out.push_str(&def_name(env, printed, def));
            if !pool.list_items(args).is_empty() {
                out.push('[');
                list(pool.list_items(args), ", ", out);
                out.push(']');
            }
        }
        // A trait value type is its trait applied to its arguments
        // (trait.identity.trait-value), printed without `dyn`.
        TyData::TraitValue {
            def,
            args,
            bindings,
        } => {
            out.push_str(&def_name(env, printed, def));
            let args = pool.list_items(args);
            if !args.is_empty() || !bindings.is_empty() {
                out.push('[');
                list(args, ", ", out);
                for (k, (a, b)) in bindings.iter().enumerate() {
                    if k > 0 || !args.is_empty() {
                        out.push_str(", ");
                    }
                    let n = def_name(env, printed, *a);
                    out.push_str(n.rsplit('.').next().unwrap_or(&n));
                    out.push_str(" = ");
                    name_into(pool, env, printed, *b, out, limit);
                }
                out.push(']');
            }
        }

        TyData::Ref {
            inner,
            mutable,
            counted,
        } => {
            out.push(if counted { '*' } else { '&' });
            out.push_str(if mutable { "mut " } else { "" });
            name_into(pool, env, printed, inner, out, limit);
        }
        // Not inspectable (trait.inspectable.not.*), but a diagnostic
        // spells them, and a typed fact's identity names its pattern's
        // arguments (`annot.handle.fact.exact`): the row is part of it.
        TyData::Fn {
            params,
            result,
            row,
            suspends,
            ..
        } => {
            out.push_str(if suspends { "fn!(" } else { "fn(" });
            list(pool.list_items(params), ", ", out);
            out.push_str(") -> ");
            name_into(pool, env, printed, result, out, limit);
            let keys = pool.row_data(row).keys;
            if !keys.is_empty() {
                out.push_str(" $ ");
                list(&keys, " + ", out);
            }
        }
        TyData::Row(r) => {
            out.push_str("$(");
            list(&pool.row_data(r).keys, " + ", out);
            out.push(')');
        }
        TyData::Context(r) => {
            out.push_str("$.Context[$(");
            list(&pool.row_data(r).keys, " + ", out);
            out.push_str(")]");
        }
        TyData::Assoc { assoc, self_ty, .. } => {
            out.push('<');
            name_into(pool, env, printed, self_ty, out, limit);
            let n = def_name(env, printed, assoc);
            out.push_str(">.");
            out.push_str(n.rsplit('.').next().unwrap_or(&n));
        }
        // `types.generic.const.display`.
        TyData::Const(v) => out.push_str(&v.literal(|p| env.const_text(p))),
        TyData::Poison => out.push_str("{poison}"),
        // By its owner's path, not its program-local id: a lifted local
        // function's instance keeps a sibling's parameter
        // ([`lifted_args`]), and a stored unit names it (#2423).
        TyData::Param(p) => {
            let _ = write!(out, "T{}@{}", p.index, def_name(env, printed, p.owner));
        }
        TyData::Infer(v) => {
            let _ = write!(out, "?{}", v.raw());
        }
        TyData::Canon(_) if printed && arg_is_open(pool, t) => out.push_str("{open row}"),
        TyData::Canon(i) => {
            let _ = write!(out, "^{i}");
        }
    }
}

fn key_args(pool: &InternPool, args: TyList) -> Vec<KeyArg> {
    pool.list_items(args)
        .iter()
        .copied()
        .map(|t| {
            if is_class_ref(pool, t) {
                KeyArg::Class(A1Class::Ref)
            } else {
                KeyArg::Canon(t)
            }
        })
        .collect()
}

/// The items a type names: data types, enums and traits (a projection's
/// trait included). `seen` holds the types already walked, so a type shared
/// by its parts is walked once however large its tree.
fn items_in(pool: &InternPool, t: Ty, out: &mut Vec<DefId>, seen: &mut HashSet<Ty>) {
    if !seen.insert(t) {
        return;
    }
    crate::work::type_step();
    let list = |l: TyList, out: &mut Vec<DefId>, seen: &mut HashSet<Ty>| {
        for &x in pool.list_items(l) {
            items_in(pool, x, out, seen);
        }
    };
    match pool.get(t) {
        TyData::Adt(def, args) => {
            out.extend(def.get());
            list(args, out, seen);
        }
        TyData::TraitValue {
            def,
            args,
            bindings,
        } => {
            out.push(def);
            list(args, out, seen);
            for (_, b) in bindings {
                items_in(pool, b, out, seen);
            }
        }
        TyData::Assoc {
            trait_,
            self_ty,
            args,
            ..
        } => {
            out.push(trait_);
            items_in(pool, self_ty, out, seen);
            list(args, out, seen);
        }

        TyData::Fn { params, result, .. } => {
            list(params, out, seen);
            items_in(pool, result, out, seen);
        }
        TyData::Ref { inner, .. } => items_in(pool, inner, out, seen),
        _ => {}
    }
}

/// An item's declared types that layouts read: a data type's fields, an
/// enum's payloads, a trait's method parameters, results and row keys (a
/// slot's provider parameters) and its supertraits (a vtable's parent
/// fields, with the bindings they fix), as declared.
fn declared_types(env: &dyn ProgramEnv, def: DefId) -> Vec<Ty> {
    // ruled out: items_in records only present declaration IDs.
    if let Some(fs) = env.data_fields(def) {
        return fs;
    }
    if let Some(vs) = env.enum_declared(def) {
        return vs.into_iter().flatten().collect();
    }
    let mut out = env.decls().supertraits(def).to_vec();
    for m in env.trait_methods(def) {
        out.extend(env.params(m).unwrap_or_default());
        out.extend(env.ret(m));
        out.extend(env.row_keys(m, TyList::EMPTY));
    }
    out
}

/// `layout_hash(T)` (`crates/hd_mono/DESIGN.md` §13.8): the hash of `canon(T)` and of the
/// declarations of every item `T` names, and of every item their declared
/// types name, however far ([`reach_hash`]). A type's layout reads only
/// those, at `T`'s arguments, so the hash covers a whole recursion group
/// and ends on any recursion, a growing one (`E[List[T]]` in `E[T]`)
/// included, since it walks declarations, of which a program has finitely
/// many.
fn layout_hash(
    pool: &InternPool,
    env: &dyn ProgramEnv,
    t: Ty,
    canons: &mut CanonMemo,
    (memo, reach): (&mut HashMap<DefId, Hash128>, &mut HashMap<Ty, Hash128>),
) -> Hash128 {
    let ph = |d: DefId| env.path_hash(d);
    let mut h = StableHasher::new("layout-hash");
    h.hash(canon(pool, &ph, canons, t));
    h.hash(reach_hash(pool, env, t, canons, (memo, reach)));
    h.finish()
}

/// The item a type's own constructor names, and the parts whose items its
/// layout also reads: one level of [`items_in`]'s walk.
fn type_parts(pool: &InternPool, t: Ty) -> (Option<DefId>, Vec<Ty>) {
    match pool.get(t) {
        TyData::Adt(def, args) => (def.get(), pool.list_items(args).to_vec()),
        TyData::TraitValue {
            def,
            args,
            bindings,
        } => {
            let mut parts = pool.list_items(args).to_vec();
            parts.extend(bindings.into_iter().map(|(_, b)| b));
            (Some(def), parts)
        }
        TyData::Assoc {
            trait_,
            self_ty,
            args,
            ..
        } => {
            let mut parts = vec![self_ty];
            parts.extend_from_slice(pool.list_items(args));
            (Some(trait_), parts)
        }

        TyData::Fn { params, result, .. } => {
            let mut parts = pool.list_items(params).to_vec();
            parts.push(result);
            (None, parts)
        }
        TyData::Ref { inner, .. } => (None, vec![inner]),
        _ => (None, Vec::new()),
    }
}

/// The declarations a type's layout reads, as a Merkle hash: the
/// declaration hash of the item its own constructor names, then the reach
/// hash of each part. Memoized per type in `reach` for the build, and
/// made post-order on a work stack, so each distinct type is hashed once
/// at any nesting depth: a body holding `List[List[...[i32]]]` n deep
/// costs O(n), where a walk of each of its n types was O(n^2). Two types
/// with one `canon` and the same declarations hash alike, as a set of the
/// reached declarations did.
fn reach_hash(
    pool: &InternPool,
    env: &dyn ProgramEnv,
    t: Ty,
    canons: &mut CanonMemo,
    (memo, reach): (&mut HashMap<DefId, Hash128>, &mut HashMap<Ty, Hash128>),
) -> Hash128 {
    let parts = |u| type_parts(pool, u);
    merkle(t, reach, parts, |_, own, parts, reach| {
        crate::work::type_step();
        let mut h = StableHasher::new("layout-reach");
        match own {
            Some(d) => {
                h.u8(1);
                h.hash(declarations_hash(pool, env, d, canons, memo));
            }
            None => h.u8(0),
        }
        h.len(parts.len());
        for p in parts {
            h.hash(reach[p]);
        }
        h.finish()
    })
}

/// The Merkle hash of `root` over the DAG `parts` gives, memoized in
/// `memo`: post-order on an explicit stack, each node hashed once.
fn merkle<K: Copy + Eq + std::hash::Hash, X>(
    root: K,
    memo: &mut HashMap<K, Hash128>,
    mut parts: impl FnMut(K) -> (X, Vec<K>),
    mut hash: impl FnMut(K, X, &[K], &HashMap<K, Hash128>) -> Hash128,
) -> Hash128 {
    let mut work = vec![(root, false)];
    while let Some((u, ready)) = work.pop() {
        if memo.contains_key(&u) {
            continue;
        }
        let (own, ps) = parts(u);
        if !ready {
            work.push((u, true));
            work.extend(
                (ps.into_iter())
                    .filter(|p| !memo.contains_key(p))
                    .map(|p| (p, false)),
            );
            continue;
        }
        let h = hash(u, own, &ps, memo);
        memo.insert(u, h);
    }
    memo[&root]
}

/// The hash of an item's declaration and of every declaration it reaches
/// through its declared types, memoized per item for the build. Items that
/// reach each other share one hash, over their own declarations and the
/// hashes of the items they reach outside themselves: Tarjan's algorithm
/// with an explicit stack.
fn declarations_hash(
    pool: &InternPool,
    env: &dyn ProgramEnv,
    root: DefId,
    canons: &mut CanonMemo,
    memo: &mut HashMap<DefId, Hash128>,
) -> Hash128 {
    if let Some(h) = memo.get(&root) {
        return *h;
    }
    let ph = |d: DefId| env.path_hash(d);
    // An item's own hash and the items its declared types name.
    let read = |d: DefId, canons: &mut CanonMemo| {
        let mut h = StableHasher::new("declaration");
        h.hash(ph(d));
        // The kind and shape: `declared_types` flattens an enum's payloads,
        // so `data D: x: string` and `enum D: V(x: string)` would hash
        // alike, though their layouts differ.
        if env.data_fields(d).is_some() {
            h.u8(1);
        } else if let Some(vs) = env.enum_declared(d) {
            h.u8(2);
            h.len(vs.len());
            for v in &vs {
                h.len(v.len());
            }
        } else {
            h.u8(3);
        }
        let mut names = Vec::new();
        let mut seen = HashSet::default();
        let tys = declared_types(env, d);
        h.len(tys.len());
        for t in tys {
            h.hash(canon(pool, &ph, canons, t));
            items_in(pool, t, &mut names, &mut seen);
        }
        names.sort_stable_by_key(|n| n.raw());
        names.dedup();
        (h.finish(), names)
    };
    let mut nodes = HashMap::default();
    hd_base::scc::Online::default().visit(root, |event| {
        match event {
            hd_base::scc::Event::Enter(d, out) => {
                if memo.contains_key(&d) {
                    return false;
                }
                let (own, names) = read(d, canons);
                out.extend_from_slice(&names);
                nodes.insert(d, (own, names));
            }
            hd_base::scc::Event::Component(members, _) => {
                let inside: HashSet<DefId> = members.iter().copied().collect();
                let mut owns = Vec::new();
                let mut outside = Vec::new();
                for m in members {
                    owns.push(nodes[m].0);
                    for n in &nodes[m].1 {
                        if !inside.contains(n) {
                            outside.push(memo[n]);
                        }
                    }
                }
                owns.sort_stable();
                outside.sort_stable();
                outside.dedup();
                let mut h = StableHasher::new("declarations");
                h.len(owns.len());
                for o in owns {
                    h.hash(o);
                }
                h.len(outside.len());
                for o in outside {
                    h.hash(o);
                }
                let hash = h.finish();
                for &m in members {
                    memo.insert(m, hash);
                }
            }
            hd_base::scc::Event::Edge(_, _) | hd_base::scc::Event::Finish(_) => {}
        }
        true
    });
    memo[&root]
}

type SelectKey = (DefId, Ty, TyList, Option<DefId>);

/// What selection picked (`crates/hd_check/DESIGN.md` (trait solver) §8.3): an impl and its
/// arguments, or the compiler's impl of a sealed trait (§3.9), whose
/// methods are lowered per type.
#[derive(Clone)]
enum Picked {
    Impl(DefId, Vec<Ty>),
    StructuralClone,
    Builtin,
}

/// A method's declaration names its trait. Include the full applied
/// arguments and any fixed implementation choice, even for builtins.
type MethodKey = (DefId, Ty, TyList, Option<DefId>);

struct Cx<'a> {
    // Like rustc's fn_sig and resolve_instance_raw queries, share the
    // signature and the resolved instance separately. Cost: one entry
    // per distinct applied signature or resolution in this collection.
    signatures: HashMap<(DefId, TyList, Ty), Hash128>,
    methods: HashMap<MethodKey, CallTarget>,
    direct: HashMap<(DefId, TyList), CallTarget>,
    unsupplied: HashSet<(DefId, Ty)>,
    effects: Option<Box<dyn effects::Store + 'a>>,
    pool: &'a InternPool,
    env: &'a dyn ProgramEnv,
    solver: &'a dyn Solver,
    /// Selection's context: no parameters in scope, one memo for the build.
    penv: ParamEnv,
    memo: BodyMemo,
    /// The build's selections, by `(trait, self type, trait arguments,
    /// chosen impl)`: the impl and its arguments (`crates/hd_check/DESIGN.md` (trait solver) §8.3).
    selected: HashMap<SelectKey, Picked>,
    /// Per item: which of its own type parameters need their exact
    /// representation (A1's representation summary, §13.2).
    permission_sensitive: HashMap<DefId, bool>,
    permission_shared: HashMap<Ty, Ty>,
    /// `canon` per type, for the build: instance keys, layout hashes and
    /// call targets read each type's digest once.
    canons: CanonMemo,
    /// `declarations_hash` per item, for the build.
    layouts: HashMap<DefId, Hash128>,
    /// `reach_hash` per type, for the build.
    reaches: HashMap<Ty, Hash128>,
    /// Nesting depth per type, so a type shared by its parts is walked
    /// once however large its tree (`crates/hd_mono/DESIGN.md` §13.4).
    depths: HashMap<Ty, u32>,
    /// The instruction being scanned: its syntax node, where an instance
    /// request over a limit is reported.
    at: Option<SourceAt>,
    /// Set when collection stops at a limit.
    too_deep: Option<TooDeep>,
    out: Collected,
    work: Vec<InstId>,
    /// Whether the program joins REPL inputs ([`collect`]).
    joined_inputs: bool,
    /// The pipeline's body-unit passes (`plan`).
    planner: &'a dyn Planner,
    /// Each body's plan, once per build: by item, and by self type for a
    /// compiler-supplied body.
    plans: HashMap<(DefId, Option<Ty>), Option<Arc<BodyPlan>>>,
    /// Each callee's [`Cx::spec_params`], once per build.
    spec_params: HashMap<DefId, Option<Vec<bool>>>,
    /// Each item's instance body at its arguments, once per build
    /// (`ProgramEnv::instance_body`): an item's sub-body instances, a
    /// closure each, share it rather than each holding a copy.
    item_bodies: HashMap<(DefId, TyList), Option<Arc<Body>>>,
    fact_origins: facts::Origins,
    fact_sources: HashMap<(DefId, TyList), facts::Origin>,
    fact_contexts: HashMap<InstId, facts::Origin>,
    target_ids: HashMap<Hash128, InstId>,
    fact_proofs: HashMap<(usize, facts::Origin), Arc<Vec<facts::Origin>>>,
    fact_body_storage: Vec<Arc<Body>>,
    /// Each item's generic local functions' parameter ranges, once per
    /// build (`ProgramEnv::local_scopes`).
    local_scopes: HashMap<DefId, LocalScopes>,
    /// Each scanned body's instruction sub-bodies (`Body::inst_subs`), by
    /// the body's address and length: a body that holds many closures is
    /// scanned once per closure, and each scan reads them.
    body_subs: HashMap<(usize, usize), Arc<Vec<u32>>>,
    /// Each item's deepest closed type in its source body (§13.4).
    closed_depths: HashMap<DefId, u32>,
    /// How the instance being scanned reaches the requests it makes now:
    /// [`layout::Step::Part`] while drop glue walks a type's parts.
    step: layout::Step,
    /// Concrete types already tested for a `std.rt.Drop` implementation.
    drop_checked: HashSet<Ty>,
    /// One node per concrete instantiated trait, across coercion sites.
    vtables: HashMap<(Ty, DefId, TyList), VTableId>,
    /// The slots built tables leave unresolved, by method, until a call
    /// through a trait value names it ([`Cx::note_dyn`]).
    pending: HashMap<DefId, Vec<PendingSlot>>,
    /// The default methods of host handle trees, by method, each with its
    /// body's instance arguments, until a call names it ([`Cx::note_dyn`]).
    host_pending: HashMap<DefId, Vec<TyList>>,
    /// The tables [`Cx::exclusive_slots`] has looked at, a prefix of
    /// [`Collected::vtables`], and the slots resolved later, each with its
    /// table and method, that it has not ([`Cx::note_dyn`]).
    slots_seen: usize,
    late_slots: Vec<(VTableId, usize, DefId)>,
    /// The trait methods some dynamic call reaches with a receiver that
    /// its caller loans no object exclusively for (a reference, or a member
    /// reference's adapter), and the slots [`Cx::exclusive_slots`] gave an
    /// exclusive copy, each with its plain target.
    dyn_shared: HashSet<DefId>,
    exclusive_slotted: Vec<(VTableId, usize, DefId, CallTarget)>,
    /// Per scanned instance, each trait whose table layout its code may
    /// read: a trait value type among its values, its row keys, or the
    /// row keys of a function value it holds ([`Cx::fold_slot_facts`]).
    slot_users: Vec<(InstId, DefId)>,
    /// Per scanned instance, each table its coercions build.
    table_users: Vec<(InstId, VTableId)>,
    /// Each lifted `Wire` crossing literal an instance numbers: its
    /// number, its function's code instance and type (`fn.crossing.lift`).
    crossings: Vec<(u64, Hash128, Ty)>,
    /// The number of each literal's code instance, in expected O(1),
    /// while `crossings` retains the deterministic first-seen order of
    /// dispatcher arms. Numbers are dense, in that order, and counted
    /// apart for literals that suspend, which only steps run, and those
    /// that do not, which only workers run: so each dispatcher jumps on
    /// its number through one table.
    crossing_numbers: HashMap<Hash128, u64>,
    /// The literals numbered so far that suspend, and that do not.
    crossing_counts: [u64; 2],
    /// `step_pick`, once a body calls it: generated after the worklist
    /// drains, as `crossing_run` is.
    step_pick: Option<(DefId, TyList)>,
    /// `step_pick`'s arms: the code instance each calls, in order.
    step_arms: Vec<Hash128>,
    /// Whether a body runs a step in an instance of its own (`step_sent`).
    step_sends: bool,
    /// The host-operation intrinsics noted so far, at their arguments
    /// ([`Cx::note_host_intrinsic`]).
    host_intrinsics: HashSet<(DefId, TyList)>,
    /// [`ProgramEnv::step_items`], resolved once.
    steps: Option<(DefId, DefId)>,
    /// `crossing_run`, once a body calls it: its body waits for every
    /// literal, so it is generated after the worklist drains.
    crossing_run: Option<DefId>,
    /// The dispatcher's arms: the code instance each calls, in order.
    crossing_arms: Vec<Hash128>,
    /// Whether a body sends a crossing to a worker (`crossing_sent`).
    worker_sends: bool,
    /// [`ProgramEnv::crossing_items`], resolved once: a scan asks per call.
    crossing: Option<(DefId, DefId, DefId, DefId)>,
    /// The instances scanned while no thread had started, which skipped
    /// code under a `threads_reachable()` guard (`module.rt.thread.reachable`):
    /// each is scanned again once one does (`Collected::threads`).
    unthreaded: Vec<InstId>,
}

/// A table's slot whose method no call through a trait value has named
/// yet ([`Cx::vtable_node`]): what resolving its target takes.
struct PendingSlot {
    vtable: VTableId,
    /// Its index in [`slot_methods`].
    slot: usize,
    trait_: DefId,
    trait_args: TyList,
    /// The type whose implementation fills the slot.
    self_ty: Ty,
    /// The instance whose coercion built the table.
    parent: InstId,
}

/// A call its body's plan gives argument sources (`BodyPlan::spec_args`),
/// in the instance being scanned.
struct Site<'b> {
    body: &'b Body,
    /// The call instruction.
    at: usize,
    /// Its arguments' sources.
    sources: &'b [Option<Source>],
    /// Whether the call is in the scanned instance's own sub-body.
    own: bool,
    /// The scanned instance's known closures.
    known: &'b [(u32, Hash128)],
    /// The scanned instance's targets so far: the call's operands precede
    /// it, so theirs are in.
    calls: &'b HashMap<u32, Target>,
}

/// What collection rule 2 (specialization) does at a call.
enum Specialize {
    /// Call this copy.
    Copy(CallTarget),
    /// Call the plain instance.
    Plain,
    /// Record nothing (`Cx::copy_target`).
    Skip,
}

/// Collection stopped at an instantiation limit (`crates/hd_mono/DESIGN.md` §13.4):
/// `instantiation-too-deep`, at the call that would exceed it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TooDeep {
    /// The call's syntax node, in the source of the body that holds it;
    /// `None` when the request has no instruction (a root, an adapter).
    pub at: Option<SourceAt>,
    pub message: String,
}

/// The body of one call of `item` at `args` through `target`, a call
/// emission lowers in place (an intrinsic, a built-in family's method, a
/// trait method at a trait-value `Self`): its parameters are `item`'s, at
/// `args`, and its one `Call` takes them as its operands and returns the
/// result, so a function reference to such a target lowers as a direct
/// call at the same types does (§13.11). A suspending item's call is its
/// cold constructor, whose frame the body returns (`fn.ref.suspending`).
pub fn adapter_call_body(
    pool: &InternPool,
    env: &dyn ProgramEnv,
    item: DefId,
    args: TyList,
    target: &Target,
) -> StageResult<Body> {
    use hd_tir::ir::{BodyKind, Providers, TirBuilder, local_flags};
    let s = |t: Ty| subst(pool, env, item, args, t);
    let callee = match target {
        Target::Dyn => {
            let Some((trait_, _)) = env.parent(item) else {
                return err("a dynamic function reference to a method outside a trait");
            };
            let all = pool.list_items(args);
            let Some((&self_ty, targs)) = all.split_first() else {
                return err("a trait member reference without `Self`");
            };
            Callee::TraitMethod {
                trait_,
                method: item,
                self_ty,
                targs: pool.list(targs),
                choice: (ChoiceKind::TraitValue, 0),
            }
        }
        _ => Callee::Item {
            def: item,
            targs: args,
        },
    };
    let ret = s(env.ret(item).unwrap_or(Ty::VOID));
    let call_ty = if env.suspends(item) {
        pool.intern_ty(&TyData::Adt(
            AdtId::Declared(env.suspend_def()),
            pool.list(&[ret]),
        ))
    } else {
        ret
    };
    let none = NodeIdx::NONE;
    let mut tb = TirBuilder::new(item, BodyKind::Fn);
    let params: Vec<_> = env
        .params(item)
        .unwrap_or_default()
        .into_iter()
        .map(|p| {
            let t = s(p);
            (
                tb.local(t, hd_base::Symbol::from_raw(0), local_flags::PARAM, none),
                t,
            )
        })
        .collect();
    let blk = tb.open_block();
    // Each parameter moves into the call, its one use.
    let operands: Vec<_> = (params.iter())
        .map(|&(l, t)| tb.get(l, hd_tir::ir::ReadMode::Move, t, none))
        .collect();
    let call = tb.call(&callee, &operands, Providers::None, call_ty, none);
    let root = tb.close_block(blk, Some(call), call_ty, none);
    let mut body = tb
        .finish(root, &[])
        .map_err(|_| NotImplemented::bug(Stage::Collect, "a function reference's call body"))?;
    // Every type it records is the instance's, substituted (`s`).
    body.instance = true;
    Ok(body)
}

/// A failed internal check of collection: checked TIR and the impl
/// tables never give it, so it is a bug, not a construct this build lacks.
fn err<T>(what: &str) -> StageResult<T> {
    Err(NotImplemented::bug(Stage::Collect, what))
}

impl Cx<'_> {
    fn key(&mut self, item: DefId, sub: Sub, args: TyList) -> Hash128 {
        let env = self.env;
        let ph = |d: DefId| env.path_hash(d);
        let args = key_args(self.pool, args);
        instance_key(self.pool, &ph, &mut self.canons, item, sub, &args)
    }

    /// Pushes an instance that `parent` requests; returns its key. A new
    /// instance over a limit of `crates/hd_mono/DESIGN.md` §13.4 stops collection.
    fn push(
        &mut self,
        item: DefId,
        sub: Sub,
        args: TyList,
        parent: InstId,
    ) -> StageResult<Hash128> {
        self.push_known(item, sub, args, &[], parent)
    }

    /// [`Self::push`] of the instance specialized on `known` (option A2 of
    /// `crates/hd_opt/DESIGN.md` (known closure calls)), or of the plain one when `known` is empty.
    fn push_known(
        &mut self,
        item: DefId,
        sub: Sub,
        args: TyList,
        known: &[(u32, Hash128)],
        parent: InstId,
    ) -> StageResult<Hash128> {
        self.push_specialized(item, sub, args, known, &[], parent)
    }

    fn push_specialized(
        &mut self,
        item: DefId,
        sub: Sub,
        args: TyList,
        known: &[(u32, Hash128)],
        defaults: &[(u32, defaults::Value)],
        parent: InstId,
    ) -> StageResult<Hash128> {
        let table = &self.out.table;
        if let Some(id) = table.get_with_defaults(item, sub, args, known, defaults) {
            // The lookup compares the complete normalized specialization key.
            // A raw permission difference does not grow the instance graph.
            return Ok(table.key[id.idx()]);
        }
        let pool = self.pool;
        let arg_depth = pool
            .list_items(args)
            .iter()
            .map(|&t| self.depth_of(t))
            .max()
            .unwrap_or(0);
        // cost: constant-time growth and chain checks against the parent's
        // cached counts (§13.4).
        let table = &self.out.table;
        let growth = table.growth(parent, args, arg_depth, self.step);
        let chain = table.request_chain_len(parent, growth);
        if growth.grown() > u32::from(MAX_DEPTH) || chain > MAX_CHAIN {
            return Err(self.stop_too_deep(item, args, parent, growth.grown(), chain));
        }
        // Like rustc's spanned mono-item edges, retain provenance when an
        // instance is first discovered. Cost: one fixed-width SourceAt per
        // instance, no type walk or parent-chain traversal. Std/generated
        // edges inherit the incoming origin; a user instruction starts one.
        let origin = if parent == InstId::NONE {
            SourceAt::decl(item)
        } else {
            self.at
                .filter(|at| !self.env.source_is_std(*at))
                .unwrap_or(self.out.table.origin[parent.idx()])
        };
        let key = defaults::key(self.key(item, sub, args), known, defaults);
        let (id, _) = self
            .out
            .table
            .push_with_defaults(item, sub, args, known, defaults, growth, parent, key);
        self.out.table.origin[id.idx()] = origin;
        self.target_ids.insert(key, id);
        self.work.push(id);
        Ok(key)
    }

    /// Stage 8 (#1118): call `at` of `body` (instance `caller`'s) as a
    /// call of its callee's exclusive copy, where the callee has one, the
    /// target is its plain instance, and the arguments qualify
    /// (`hd_tir::own::exclusive_call`); else `t`. In release the copy is
    /// one of the instance body.
    fn exclusive_target(
        &mut self,
        (body, loans): (&Body, &std::cell::OnceCell<Vec<u32>>),
        at: usize,
        t: CallTarget,
        caller: InstId,
    ) -> StageResult<CallTarget> {
        if !self.plain_instance(&t) {
            return Ok(t);
        }
        let Some((relies, copy)) = self.env.exclusive_body(t.item, t.args) else {
            return Ok(t);
        };
        let own = self.own_exclusive(body, caller);
        let loaned = loans.get_or_init(|| hd_tir::own::exclusive_loans(body));
        if !hd_tir::own::exclusive_call(body, at, relies, own, loaned) {
            return Ok(t);
        }
        let mark = [defaults::EXCLUSIVE];
        let key = self.push_copy(t.item, t.args, &mark, || copy, caller)?;
        Ok(CallTarget { key, ..t })
    }

    /// Whether `t` targets its item's plain instance.
    fn plain_instance(&self, t: &CallTarget) -> bool {
        let table = &self.out.table;
        t.kind == TargetKind::Instance
            && table
                .get(t.item, Sub::Body(0), t.args)
                .is_some_and(|p| table.key[p.idx()] == t.key)
    }

    /// The exclusive mask `body` of instance `caller` relies on: its own
    /// exclusive copy's, or 0 when `body` is no such copy.
    fn own_exclusive(&self, body: &Body, caller: InstId) -> u64 {
        match body.sub_flags.first() {
            Some(f) if f & hd_tir::ir::sub_flags::EXCLUSIVE != 0 => {
                let table = &self.out.table;
                let (item, args) = (table.item[caller.idx()], table.args[caller.idx()]);
                self.env.exclusive_body(item, args).map_or(0, |e| e.0)
            }
            _ => 0,
        }
    }

    /// [`Self::push_specialized`] of the copy of `item`'s body at `args`
    /// that `defaults` marks, recording `copy` as the body it runs.
    fn push_copy(
        &mut self,
        item: DefId,
        args: TyList,
        defaults: &[(u32, defaults::Value)],
        copy: impl FnOnce() -> Arc<Body>,
        parent: InstId,
    ) -> StageResult<Hash128> {
        let key = self.push_specialized(item, Sub::Body(0), args, &[], defaults, parent)?;
        let table = &self.out.table;
        if let Some(id) = table.get_with_defaults(item, Sub::Body(0), args, &[], defaults) {
            self.out.instance_bodies.entry(id).or_insert_with(copy);
        }
        Ok(key)
    }

    /// Argument promotion (#1151): call `at` of `body` (instance
    /// `caller`'s) as a call of its callee's promoted copy at its type
    /// arguments, where the callee has one, the target is its plain
    /// instance, and each promoted argument is a reference to a local of
    /// `body` (`hd_tir::own::promote`). In release the copy is one of the
    /// instance body.
    fn promoted_target(
        &mut self,
        (body, facts, loans): (
            &Body,
            &std::cell::OnceCell<hd_tir::own::promote::Promotion>,
            &std::cell::OnceCell<Vec<u32>>,
        ),
        at: usize,
        t: &CallTarget,
        caller: InstId,
    ) -> StageResult<Option<CallTarget>> {
        if !self.plain_instance(t) {
            return Ok(None);
        }
        // A call that may also run the exclusive copy runs the promoted
        // copy of that one, which borrows what it reads across calls.
        let exclusive = self
            .env
            .exclusive_body(t.item, t.args)
            .is_some_and(|(relies, _)| {
                let own = self.own_exclusive(body, caller);
                let loaned = loans.get_or_init(|| hd_tir::own::exclusive_loans(body));
                hd_tir::own::exclusive_call(body, at, relies, own, loaned)
            });
        // The body's facts, made at its first call site that gets here.
        let facts = facts.get_or_init(|| hd_tir::own::promote::Promotion::new(body));
        let want = hd_tir::own::promote::promotable_args_in(body, at, facts);
        let held = want & hd_tir::own::promote::held_args(body, at);
        let Some((by_value, copy)) = (want != 0)
            .then(|| {
                self.env
                    .promoted_body(t.item, t.args, exclusive, (want, held))
            })
            .flatten()
        else {
            return Ok(None);
        };
        // The callee intersects its mask with `want`; the caller's body and
        // promotion facts have not changed, so this subset is already proved.
        let marks = [defaults::promoted(by_value), defaults::EXCLUSIVE];
        let mark = if exclusive { &marks[..] } else { &marks[..1] };
        let key = self.push_copy(t.item, t.args, mark, || copy, caller)?;
        Ok(Some(CallTarget { key, ..t.clone() }))
    }

    /// A direct call that omits a pure constant default can use a body whose
    /// constant decisions were folded before either collection or emission.
    fn default_target(
        &mut self,
        body: &Body,
        at: usize,
        def: DefId,
        targs: TyList,
        parent: InstId,
    ) -> StageResult<Option<CallTarget>> {
        if self.env.intrinsic(def).is_some() || !self.env.has_body(def) {
            return Ok(None);
        }
        let operands = body.record(body.data[at][1]);
        let values: Vec<_> = operands[..operands.len().saturating_sub(3)]
            .iter()
            .enumerate()
            .filter_map(|(p, &word)| {
                let i = hd_tir::ir::Ref(word).as_inst()?.0 as usize;
                if body.tags.get(i) != Some(&Tag::DefaultCall) {
                    return None;
                }
                let default = *body.record(body.data[i][0]).first()?;
                let value = defaults::constant(
                    self.env.body(DefId::from_raw(default))?,
                    self.pool.target(),
                )?;
                Some((hd_tir::ir::u32_of(p), value))
            })
            .collect();
        if values.is_empty() {
            return Ok(None);
        }
        let args = self.classify(def, self.pool.list_items(targs));
        let inst = rowless(self.pool, self.env, def, args);
        // The copy of the body the instance runs: its instance body, whose
        // summary decides how the copy takes its parameters.
        let instance = self.item_body(def, inst)?;
        let Some(callee) = instance.as_deref().or_else(|| self.env.body(def)) else {
            return Ok(None);
        };
        let transformed = hd_tir::replay::remade(
            || self.env.names(),
            "specialize_defaults",
            callee,
            |callee, rec| {
                rec.given("defaults", &values);
                defaults::specialize(callee, &values, self.pool.target())
            },
        );
        let Some(transformed) = transformed else {
            return Ok(None);
        };
        let key = self.push_copy(def, inst, &values, || Arc::new(transformed), parent)?;
        Ok(Some(self.instance_target(key, def, args)))
    }

    /// The target of the instance `key` of `def` at `args`, its return
    /// type substituted.
    fn instance_target(&self, key: Hash128, def: DefId, args: TyList) -> CallTarget {
        let ret = self.env.ret(def).unwrap_or(Ty::VOID);
        CallTarget {
            key,
            item: def,
            args,
            ret: subst(self.pool, self.env, def, args, ret),
            kind: TargetKind::Instance,
            lends: 0,
        }
    }

    /// The nesting depth of `t`: 1 for a type with no type parts, else one
    /// more than its deepest part. A row counts its keys as parts.
    fn depth_of(&mut self, t: Ty) -> u32 {
        type_argument_depth(self.pool, &mut self.depths, t)
    }

    /// Records the stop at a limit (`crates/hd_mono/DESIGN.md` §13.4): the request of
    /// `item` at `args` from `parent`, at the instruction being scanned,
    /// with the first three instances of the chain and the last.
    fn stop_too_deep(
        &mut self,
        item: DefId,
        args: TyList,
        parent: InstId,
        depth: u32,
        chain: u32,
    ) -> NotImplemented {
        let table = &self.out.table;
        let mut ids = Vec::new();
        let mut p = parent;
        while p != InstId::NONE {
            ids.push(p);
            p = table.parent[p.idx()];
        }
        ids.reverse();
        // Each type argument is cut at `SHOWN_TYPE_MAX`: the last
        // instance's can have 2^33 leaves.
        let name = |item: DefId, args: TyList| {
            let args = self.pool.list_items(args);
            if args.is_empty() {
                format!("`{}`", self.env.describe(item))
            } else {
                let shown: Vec<String> = args
                    .iter()
                    .map(|&t| shown_type(self.pool, self.env, t))
                    .collect();
                format!("`{}[{}]`", self.env.describe(item), shown.join(", "))
            }
        };
        let mut shown: Vec<String> = ids
            .iter()
            .take(3)
            .map(|id| name(table.item[id.idx()], table.args[id.idx()]))
            .collect();
        if ids.len() > 3 {
            shown.push("...".to_owned());
        }
        shown.push(name(item, args));
        let last = format!("`{}`", self.env.describe(item));
        let why = if depth > u32::from(MAX_DEPTH) {
            format!(
                "its type arguments nest {depth} deeper than where it began, past the limit of {MAX_DEPTH}"
            )
        } else {
            format!("its generic request chain is {chain} long, past the limit of {MAX_CHAIN}")
        };
        let message = format!(
            "instantiating {last} does not end: {why}; the chain: {}",
            shown.join(" -> ")
        );
        self.too_deep = Some(TooDeep {
            at: self.at,
            message,
        });
        NotImplemented::new(Stage::Collect, "instantiation-too-deep")
    }

    /// A reference's permission affects identity and implementation selection,
    /// not its physical layout. Keep it when this body or a generic callee
    /// can observe it; otherwise share the same instance for both permissions.
    fn observes_permission(&mut self, def: DefId, visiting: &mut Vec<DefId>) -> bool {
        if let Some(&sensitive) = self.permission_sensitive.get(&def) {
            return sensitive;
        }
        if visiting.contains(&def) {
            return true;
        }
        let (pool, env) = (self.pool, self.env);
        let Some(body) = env.shape_body(def) else {
            return true;
        };
        visiting.push(def);
        let sensitive = (0..body.len()).any(|i| match body.tags[i] {
            Tag::CallValue | Tag::AwaitValue | Tag::DefaultCall => true,
            Tag::Coerce => {
                let kind = body.record(body.data[i][1]).first().copied();
                match kind {
                    Some(k) if k == Coercion::RowAdapt as u32 => {
                        // A row wrapper embeds whole key IDs and projections;
                        // equal two-word function layouts cannot erase those.
                        pool.has_param(body.value_ty(body.data[i][0]).unwrap_or(Ty::POISON))
                            || pool.has_param(body.ty[i])
                    }
                    Some(k) if k == Coercion::RefToTraitValue as u32 => {
                        pool.has_param(body.value_ty(body.data[i][0]).unwrap_or(Ty::POISON))
                    }
                    _ => false,
                }
            }
            Tag::Call | Tag::Await => match body.callee(i) {
                Some(Callee::TraitMethod { self_ty, targs, .. }) => {
                    pool.has_param(self_ty)
                        || pool.list_items(targs).iter().any(|t| pool.has_param(*t))
                }
                Some(Callee::Item { def: callee, targs })
                    if pool.list_items(targs).iter().any(|t| pool.has_param(*t)) =>
                {
                    if let Some(key) = env.intrinsic(callee) {
                        matches!(key.as_str(), "type_id_of" | "downcast_ref" | "downcast_mut")
                    } else {
                        self.observes_permission(callee, visiting)
                    }
                }
                _ => false,
            },
            _ => false,
        });
        visiting.pop();
        self.permission_sensitive.insert(def, sensitive);
        sensitive
    }

    fn shared_permission_type(&mut self, ty: Ty) -> Ty {
        if let Some(&shared) = self.permission_shared.get(&ty) {
            return shared;
        }
        let pool = self.pool;
        let mut list = |args: TyList| {
            let args: Vec<Ty> = pool
                .list_items(args)
                .iter()
                .map(|t| self.shared_permission_type(*t))
                .collect();
            pool.list(&args)
        };
        let data = match pool.get(ty) {
            TyData::Ref { inner, counted, .. } => TyData::Ref {
                inner: self.shared_permission_type(inner),
                mutable: false,
                counted,
            },
            TyData::Adt(def, args) => TyData::Adt(def, list(args)),

            // A function, trait value or projection carries a signature or
            // dictionary whose selection can distinguish the permissions.
            _ => return ty,
        };
        let shared = pool.intern_ty(&data);
        self.permission_shared.insert(ty, shared);
        shared
    }

    /// A1 (`crates/hd_mono/DESIGN.md` §13.2): an unbounded, move-only argument
    /// with the class's layout and pass mode is keyed and laid out as `REF`.
    fn classify(&mut self, def: DefId, args: &[Ty]) -> TyList {
        let shared_args: Vec<Ty> = args
            .iter()
            .map(|t| self.shared_permission_type(*t))
            .collect();
        let permission_sensitive =
            shared_args != args && self.observes_permission(def, &mut Vec::new());
        let mut a = Vec::new();
        for (k, &raw) in args.iter().enumerate() {
            let t = if permission_sensitive {
                raw
            } else {
                shared_args[k]
            };
            a.push(t);
        }
        self.pool.list(&a)
    }

    /// The target of a call of `def` at full arguments `args`.
    fn target(&mut self, def: DefId, args: TyList, parent: InstId) -> StageResult<CallTarget> {
        if let Some(hit) = self.direct.get(&(def, args)) {
            return Ok(hit.clone());
        }
        let target = self.resolve_direct(def, args, parent)?;
        // Only registered instances: the first push has already checked
        // growth and recorded the parent. Dispatchers can still be pending.
        if target.kind == TargetKind::Instance && self.target_ids.contains_key(&target.key) {
            self.direct.insert((def, args), target.clone());
        }
        Ok(target)
    }

    fn resolve_direct(
        &mut self,
        def: DefId,
        args: TyList,
        parent: InstId,
    ) -> StageResult<CallTarget> {
        let ret = self.env.ret(def).unwrap_or(Ty::VOID);
        if let Some(key) = self.env.intrinsic(def).filter(|k| {
            matches!(
                k.as_str(),
                "debug_texts"
                    | "dbg_printer"
                    | "wire_put"
                    | "wire_take"
                    | "stub_as"
                    | "interface_of"
                    | "type_number"
                    | "is_copy"
                    | "crossing_sent"
                    | "step_sent"
                    | "crossing_unique"
                    | "serve"
                    | "build_id"
            )
        }) {
            self.worker_sends |= key == "crossing_sent";
            self.step_sends |= key == "step_sent";
            return self.dbg_target(def, &key, args, parent);
        }
        // A step instance's dispatcher: generated once every literal is
        // numbered.
        if self.steps.is_some_and(|s| s.0 == def) {
            let args = self.classify(def, self.pool.list_items(args));
            let inst = rowless(self.pool, self.env, def, args);
            self.step_pick = Some((def, inst));
            let key = defaults::key(self.key(def, Sub::Body(0), inst), &[], &[]);
            return Ok(self.instance_target(key, def, args));
        }
        // The worker's dispatcher: generated once every literal is numbered.
        if self.crossing.is_some_and(|c| c.1 == def) {
            self.crossing_run = Some(def);
            return Ok(CallTarget {
                key: defaults::key(self.key(def, Sub::Body(0), TyList::EMPTY), &[], &[]),
                item: def,
                args: TyList::EMPTY,
                ret,
                kind: TargetKind::Instance,
                lends: 0,
            });
        }
        // Every other intrinsic goes through the backend's lowering table,
        // even when its std declaration has a source body. That body is only
        // a placeholder: compiling it would turn an unlowered intrinsic into
        // a run-time `panic("intrinsic")` instead of a build error. A
        // `std.simd` intrinsic is the exception: a call is its `Vector`
        // operation, and its body, which a function value of it reaches, is
        // its reference body (docs/compiler/lowering-catalog.md, SIMD "TIR").
        if self.env.intrinsic(def).as_deref() == Some("simd_bitcast") {
            bitcast_size(self.pool, self.pool.list_items(args))?;
        }
        if let Some(key) = self.env.intrinsic(def).filter(|k| !hd_tir::ir::simd_key(k)) {
            // The first thread: the code a scan skipped under a
            // `threads_reachable()` guard is reached after all.
            if key == "thread_spawn" && !self.out.threads {
                self.out.threads = true;
                self.work.append(&mut self.unthreaded);
            }
            if self.env.host_intrinsic(&key) && self.host_intrinsics.insert((def, args)) {
                self.note_host_intrinsic(def, args)?;
            }
            return Ok(CallTarget {
                key: Hash128(0),
                item: def,
                args,
                ret: subst(self.pool, self.env, def, args, ret),
                kind: TargetKind::Intrinsic(key),
                lends: 0,
            });
        }
        // A supplied tuple traversal calls its cached factory directly. Its
        // exact first argument selects the generated body; never A1-erase it.
        if self
            .pool
            .list_items(args)
            .first()
            .is_some_and(|&self_ty| self.out.supplied.contains_key(&(def, self_ty)))
        {
            let key = self.push(def, Sub::Body(0), args, parent)?;
            return Ok(self.instance_target(key, def, args));
        }
        // Specialization may leave direct calls to a supplied family's
        // factories after removing the traversal that registered them.
        if !self.env.has_body(def)
            && let Some((&self_ty, own)) = self.pool.list_items(args).split_first()
            && let Some(target) = self.supplied_target(def, self_ty, own, parent)?
        {
            return Ok(target);
        }
        // A body-less inherent method is an intrinsic method of std
        // (`trait.impl.intrinsic`), such as `f64.sqrt`: the backend lowers
        // it per self type, the impl's head under the call's arguments.
        if !self.env.has_body(def)
            && let Some((owner, _)) = self.env.parent(def)
            && let Some((head, _, _)) = self.env.impl_head(owner)
        {
            return Ok(CallTarget {
                key: Hash128(0),
                item: def,
                args: TyList::EMPTY,
                ret: subst(self.pool, self.env, def, args, ret),
                kind: TargetKind::Builtin {
                    self_ty: subst(self.pool, self.env, def, args, head),
                    op: self.env.builtin(def),
                },
                lends: 0,
            });
        }
        if !self.env.has_body(def) {
            return Err(NotImplemented::bug(
                Stage::Collect,
                format!(
                    "a call of the body-less `{}`, which is not an intrinsic",
                    self.env.describe(def)
                ),
            ));
        }
        let args = self.classify(def, self.pool.list_items(args));
        // One instance serves every row of the item's own row parameters
        // (`req.poly.one-body`, §12.4): it is keyed at the open row, and
        // the target keeps the call's rows, whose keys the caller passes
        // in the context.
        let (pool, env) = (self.pool, self.env);
        let key = self.push(def, Sub::Body(0), rowless(pool, env, def, args), parent)?;
        Ok(self.instance_target(key, def, args))
    }

    /// Selects the implementation of `trait_` for `self_ty` (`crates/hd_mono/DESIGN.md`
    /// §13.2 `select`): the impl and its arguments.
    fn select(
        &mut self,
        trait_: DefId,
        self_ty: Ty,
        trait_args: TyList,
        choice: Option<DefId>,
    ) -> StageResult<Picked> {
        let key = (trait_, self_ty, trait_args, choice);
        if let Some(hit) = self.selected.get(&key) {
            return Ok(hit.clone());
        }
        let env = self.env;
        // The sealed `Inspectable` is the compiler's at every concrete
        // type: its one method spells the type, so selection needs no
        // proof. Checking enforces where the language requires the bound
        // (`trait.inspectable.*`); a compiler-made lookup that the checker
        // exempts, a typed fact's read through a handle and its place in a
        // `Facts`, needs a runtime identity whatever its type arguments
        // are (`annot.handle.fact.key`, `annot.handle.fact.exact`).
        if choice.is_none()
            && (trait_ == env.decls().sealed().inspectable || env.stub_answers(trait_, self_ty))
        {
            self.selected.insert(key, Picked::Builtin);
            return Ok(Picked::Builtin);
        }
        let view = env.impls();
        // The impl and its arguments: selection's, or for an impl the
        // checker recorded, its head bound from the goal as selection binds it.
        let (at, args) = if let Some(d) = choice {
            let Some(at) = env.impl_row(d) else {
                return err("a chosen impl outside the impl tables");
            };
            (at, None)
        } else {
            // Impl heads name `&T`, as bodies and declarations do.
            let tref = ConcreteTraitRef(TraitRef {
                trait_,
                self_ty,
                args: trait_args,
            });
            let (universe, global) = env.solving();
            let mut cx = SolveCx {
                pool: self.pool.types(),
                env: &self.penv,
                universe,
                impls: view,
                decls: env.decls(),
                body_memo: &mut self.memo,
                global,
            };
            let picked = self.solver.select(&mut cx, tref).map_err(|mut e| {
                // Optional probes can discard this failure. Bound its context
                // before expanding a shared type graph into a printed tree.
                e.what = format!(
                    "{} while selecting trait `{}` for type `{}`",
                    e.what,
                    env.describe(trait_),
                    shown_type(self.pool, env, self_ty)
                );
                e
            })?;
            match picked {
                Selection::Impl { impl_row, args } => (impl_row, Some(args)),
                Selection::Builtin(hd_types::solver::BuiltinImpl::StructuralClone) => {
                    self.selected.insert(key, Picked::StructuralClone);
                    return Ok(Picked::StructuralClone);
                }
                Selection::Builtin(_) => {
                    self.selected.insert(key, Picked::Builtin);
                    return Ok(Picked::Builtin);
                }
            }
        };
        let Some(t) = view.table(at.module) else {
            return err("a selection outside the impl tables");
        };
        let row = at.row as usize;
        let impl_ = t.def[row];
        let types = self.pool.types();
        // Selection leaves a parameter nothing fixes as poison.
        let args = if let Some(args) = args {
            Some(types.list_items(args).to_vec()).filter(|a| !a.contains(&Ty::POISON))
        } else {
            let goal = types.list_items(trait_args);
            hd_types::solver::impl_args(types, view, t, row, self_ty, goal)
        };
        let Some(args) = args else {
            return err("an impl parameter that its head does not fix (a `Bind` step)");
        };
        let picked = Picked::Impl(impl_, args);
        self.selected.insert(key, picked.clone());
        Ok(picked)
    }

    /// Collects the boundary dependencies of the types in the entry
    /// rows' provider signatures, before the work queue scans: each host
    /// capability method's arguments cross out of hd and its result
    /// crosses in (`module.boundary.direction`), so an argument's private
    /// types need `encode` and a result's need `decode`. Checking already
    /// reports a missing trait at the signature; the instances here keep
    /// the codecs reachable for emission.
    /// A trait value a result brings in is a host handle, whose methods
    /// cross the same boundary.
    fn note_boundary_codecs(&mut self, roots: &[(DefId, TyList)]) -> StageResult<()> {
        let mut visited = HashSet::default();
        let mut handles = HashSet::default();
        let mut keys = Vec::new();
        for (def, args) in roots {
            keys.extend(
                self.env
                    .row_keys(*def, *args)
                    .into_iter()
                    .map(|key| (key, BoundaryRoot::Provider)),
            );
        }
        // A provider's, a supertrait's or a returned handle's key: only a
        // handle's table links its tree's default bodies.
        while let Some((key, root)) = keys.pop() {
            if let Some(bridge) = self.env.host_bridge(key) {
                keys.push((bridge.wire, root));
                continue;
            }
            // cost: each returned handle's method tree is collected once,
            // independently of provider/supertrait visits and return sites.
            if matches!(root, BoundaryRoot::Handle(_)) && handles.insert(key) {
                self.note_host_defaults(key);
            }
            let TyData::TraitValue {
                def: trait_,
                args: targs,
                ..
            } = self.pool.get(key)
            else {
                continue;
            };
            // A supertrait uses its table's format. A returned handle
            // selects its own ABI row unless it crosses a package boundary.
            let boundary = match root {
                BoundaryRoot::Super(kind) => kind,
                BoundaryRoot::Handle(HostBoundary::Package) => HostBoundary::Package,
                BoundaryRoot::Handle(_) => self.env.host_boundary(trait_, true),
                BoundaryRoot::Provider => self.env.host_boundary(trait_, false),
            };
            if !visited.insert((trait_, targs, boundary)) {
                continue;
            }
            self.out.host_traits.insert(trait_);
            let full = self.pool.list(
                &std::iter::once(class_ref(self.pool))
                    .chain(self.pool.list_items(targs).iter().copied())
                    .collect::<Vec<_>>(),
            );
            for &parent in self.env.decls().supertraits(trait_) {
                let parent = subst(self.pool, self.env, trait_, full, parent);
                keys.push((parent, BoundaryRoot::Super(boundary)));
            }
            for m in self.env.trait_methods(trait_) {
                let params = self.env.params(m).unwrap_or_default();
                for p in params.into_iter().skip(1) {
                    let p = subst(self.pool, self.env, m, full, p);
                    self.note_boundary_value(p, true, boundary, &mut Vec::new())?;
                }
                let ret = self.env.ret(m).unwrap_or(Ty::VOID);
                let ret = subst(self.pool, self.env, m, full, ret);
                self.note_boundary_value(ret, false, boundary, &mut keys)?;
            }
        }
        Ok(())
    }

    /// Records the default methods of host handle `handle`'s trait and of
    /// every supertrait instance it reaches, each an ordinary body at
    /// `Self` = `handle` that dispatches through the handle's own table,
    /// as rustc's vtable entry for a default method is its instance at the
    /// implementing type (`rustc_trait_selection::traits::vtable`). It runs
    /// before the scan, so no call has named one yet. Cost: one visit per
    /// trait instance of the tree.
    fn note_host_defaults(&mut self, handle: Ty) {
        let (pool, env) = (self.pool, self.env);
        let mut seen = HashSet::default();
        let mut todo = vec![handle];
        while let Some(at) = todo.pop() {
            let TyData::TraitValue { def, args, .. } = pool.get(at) else {
                continue;
            };
            if !seen.insert(at) {
                continue;
            }
            let full = pool.list(
                &std::iter::once(handle)
                    .chain(pool.list_items(args).iter().copied())
                    .collect::<Vec<_>>(),
            );
            for m in slot_methods(env, def) {
                work::dyn_host_defaults(1);
                if env.has_body(m) {
                    self.host_pending.entry(m).or_default().push(full);
                }
            }
            todo.extend(dyn_graph::direct_supers(pool, env, def, args, handle));
        }
    }

    /// Records the host codec a private-field type in a boundary value
    /// needs: `encode` when `out` (the value leaves hd), `decode`
    /// otherwise. A public wrapper still needs the
    /// codecs of the private types inside it. The trait values inside it
    /// go to `handles`, each a returned handle's key.
    fn note_boundary_value(
        &mut self,
        ty: Ty,
        out: bool,
        boundary: HostBoundary,
        handles: &mut Vec<(Ty, BoundaryRoot)>,
    ) -> StageResult<()> {
        let mut todo = vec![ty];
        let mut seen = HashSet::default();
        while let Some(ty) = todo.pop() {
            if !seen.insert(ty) {
                continue;
            }
            match self.pool.get(ty) {
                // A trait value reference to a host handle crosses as the
                // handle, which `host_provider` puts behind a new object.
                TyData::Ref { inner, .. } => {
                    if !out && is_trait_value(self.pool, inner) {
                        // The wrapper builds a handle value. Reference permission
                        // stays in the boundary key, not its payload type.
                        let (provider, value) = self
                            .env
                            .host_bridge(inner)
                            .map_or((self.env.host_items().host_provider, inner), |bridge| {
                                (bridge.adapter, bridge.wire)
                            });
                        let at = self.pool.list(&[value]);
                        let wrap = self.target(provider, at, InstId::NONE)?;
                        self.out.boundary.entry(ty).or_default().handle_ref = Some(wrap.key);
                    }
                    todo.push(inner);
                }
                TyData::Adt(def, args) => {
                    // A sequence or a map crosses through its traits, before
                    // a private field would send it through its codec.
                    if def.get().is_some_and(|def| {
                        self.env.std_kind(def) == layout::StdKind::Other
                            && self.env.data_fields(def).is_some()
                    }) && let Some(parts) = self.note_collection(ty, out)?
                    {
                        todo.extend(parts);
                        continue;
                    }
                    if boundary != HostBoundary::Abi
                        && def.get().is_some_and(|def| self.env.has_private_field(def))
                    {
                        self.note_private_boundary(ty, out, boundary == HostBoundary::Package)?;
                        // The opaque codec defines the entire wire value. Its
                        // representation fields need neither codecs nor handles.
                        continue;
                    }
                    todo.extend(self.pool.list_items(args).iter().copied());
                    let Some(def) = def.get() else { continue };
                    for field in self.env.data_fields(def).unwrap_or_default() {
                        todo.push(subst(self.pool, self.env, def, args, field));
                    }
                    if let Some(variants) = self.env.enum_declared(def) {
                        for variant in variants {
                            for field in variant {
                                todo.push(subst(self.pool, self.env, def, args, field));
                            }
                        }
                    }
                }

                TyData::TraitValue { .. } => handles.push((ty, BoundaryRoot::Handle(boundary))),
                _ => {}
            }
        }
        Ok(())
    }

    /// Records the instances the codec of `ty` calls in direction `out`
    /// when it crosses as a sequence or a map, keyed on its traits
    /// ([`SeqCodec`], [`TableCodec`]; `hd_check`'s `collection_parts`
    /// proved them), and returns the types inside it. `None` for a type
    /// that implements neither `AsSpan` nor `FromMapLiteral`.
    /// Cost: one head match per candidate impl, then one selection per
    /// method.
    fn note_collection(&mut self, ty: Ty, out: bool) -> StageResult<Option<Vec<Ty>>> {
        let (pool, env) = (self.pool, self.env);
        let b = env.host_items().boundary;
        let fixed =
            |trait_| hd_types::solver::self_fixed_args(pool.types(), env.impls(), trait_, ty);
        let none = InstId::NONE;
        if let Some(args) = fixed(b.as_span)
            && let [elem] = *pool.list_items(args)
            && self.select(b.as_span, ty, args, None).is_ok()
        {
            let mut seq = self.out.boundary.get(&ty).and_then(|c| c.seq.clone());
            let seq = seq.get_or_insert(SeqCodec {
                elem,
                span: None,
                build: None,
            });
            if out && seq.span.is_none() {
                seq.span = Some([
                    self.method_target(b.as_span, b.span_base, ty, &[elem], None, none)?,
                    self.method_target(b.as_span, b.span_len, ty, &[elem], None, none)?,
                ]);
            }
            if !out && seq.build.is_none() {
                seq.build = Some([
                    self.target(b.room, TyList::EMPTY, none)?,
                    self.target(b.run_of_room, args, none)?,
                    self.method_target(b.from_list, b.list_with_capacity, ty, &[elem], None, none)?,
                    self.method_target(b.from_list, b.extend_run, ty, &[elem], None, none)?,
                ]);
            }
            self.out.boundary.entry(ty).or_default().seq = Some(seq.clone());
            return Ok(Some(vec![elem]));
        }
        let Some(args) = fixed(b.from_map) else {
            return Ok(None);
        };
        let [key, value] = *pool.list_items(args) else {
            return Ok(None);
        };
        if self.select(b.from_map, ty, args, None).is_err() {
            return Ok(None);
        }
        let mut table = self.out.boundary.get(&ty).and_then(|c| c.table.clone());
        let table = table.get_or_insert(TableCodec {
            key,
            value,
            walk: None,
            build: None,
        });
        if out && table.walk.is_none() {
            let borrowed = |inner| {
                pool.intern_ty(&TyData::Ref {
                    inner,
                    mutable: false,
                    counted: false,
                })
            };
            let item = pool.product(pool.list(&[borrowed(key), borrowed(value)]), None);
            let map = borrowed(ty);
            let Some(&assoc) = env.trait_assocs(b.iterable).first() else {
                return err("`Iterable` without its cursor type");
            };
            let cursor = close(
                pool,
                env,
                pool.intern_ty(&TyData::Assoc {
                    assoc,
                    trait_: b.iterable,
                    self_ty: map,
                    args: pool.list(&[item]),
                }),
            );
            let Some(option) = Some(env.option()).filter(|o| *o != DefId::NONE) else {
                return err("a boundary map without `Option`");
            };
            let next = pool.intern_ty(&TyData::Adt(AdtId::Declared(option), pool.list(&[item])));
            // The codec drops the cursor once it has walked it.
            self.note_drop(cursor, none)?;
            table.walk = Some((
                cursor,
                next,
                [
                    self.method_target(b.iterable, b.into_iter, map, &[item], None, none)?,
                    self.method_target(b.exact, b.len, cursor, &[item], None, none)?,
                    self.method_target(b.iterator, b.next, cursor, &[item], None, none)?,
                ],
            ));
        }
        if !out && table.build.is_none() {
            table.build = Some([
                self.method_target(
                    b.from_map,
                    b.map_with_capacity,
                    ty,
                    &[key, value],
                    None,
                    none,
                )?,
                self.method_target(b.from_map, b.insert, ty, &[key, value], None, none)?,
            ]);
        }
        self.out.boundary.entry(ty).or_default().table = Some(table.clone());
        Ok(Some(vec![key, value]))
    }

    /// Records the host codecs of an intrinsic lowered as a host operation
    /// ([`ProgramEnv::host_intrinsic`]), at its instance arguments `args`:
    /// its parameters leave hd and its result's payload enters it, the
    /// same directions a host row's method takes
    /// (`module.boundary.direction`, [`Cx::note_boundary_codecs`]), so
    /// the backend's codec for each finds its instances in
    /// [`Collected::boundary`] as any host row's does. The component
    /// model's canonical ABI likewise derives a lift and a lower from the
    /// value's type wherever a value crosses, whatever import crosses it.
    /// Cost: one boundary walk per parameter and the result, once per
    /// instance.
    fn note_host_intrinsic(&mut self, def: DefId, args: TyList) -> StageResult<()> {
        let (pool, env) = (self.pool, self.env);
        let mut handles = Vec::new();
        for p in env.params(def).unwrap_or_default() {
            let p = subst(pool, env, def, args, p);
            self.note_boundary_value(p, true, HostBoundary::Profile, &mut handles)?;
        }
        let ret = subst(pool, env, def, args, env.ret(def).unwrap_or(Ty::VOID));
        let ret = match pool.get(ret) {
            TyData::Adt(AdtId::Declared(s), inner) if s == env.suspend_def() => {
                match *pool.list_items(inner) {
                    [payload] => payload,
                    _ => return err("a `Suspend` without one payload type"),
                }
            }
            _ => ret,
        };
        self.note_boundary_value(ret, false, HostBoundary::Profile, &mut handles)?;
        if !handles.is_empty() {
            return err("a host-operation intrinsic that crosses a trait value");
        }
        Ok(())
    }

    fn note_private_boundary(&mut self, ty: Ty, out: bool, package: bool) -> StageResult<()> {
        let items = self.env.host_items();
        let def = match (out, package) {
            (true, true) => items.package_encode,
            (true, false) => items.encode,
            (false, true) => items.package_decode,
            (false, false) => items.decode,
        };
        // Outbound codecs serialize a borrowed value. In particular, a
        // non-Copy value must not acquire a second Drop owner while encoding.
        let argument = if out {
            self.pool.intern_ty(&TyData::Ref {
                inner: ty,
                mutable: false,
                counted: false,
            })
        } else {
            ty
        };
        let key = Some(
            self.target(def, self.pool.list(&[argument]), InstId::NONE)?
                .key,
        );
        let entry = self.out.boundary.entry(ty).or_default();
        match (out, package) {
            (true, true) => entry.package_encode = key,
            (true, false) => entry.encode = key,
            (false, true) => entry.package_decode = key,
            (false, false) => entry.decode = key,
        }
        Ok(())
    }

    /// A call of a compiler-supplied impl's method whose body the compiler
    /// generates per self type (`ProgramEnv::supplied_body`): an instance
    /// of the trait method at `[self_ty, targs...]`, keyed and cached like
    /// any instance. `None` when emission lowers the method itself.
    fn supplied_target(
        &mut self,
        method: DefId,
        self_ty: Ty,
        targs: &[Ty],
        parent: InstId,
    ) -> StageResult<Option<CallTarget>> {
        let key = (method, self_ty);
        if !self.out.supplied.contains_key(&key) {
            // A later family may register this method, so check the
            // live table above before using a negative factory answer.
            if self.unsupplied.contains(&key) {
                return Ok(None);
            }
            let Some(bodies) = self.env.supplied_body(method, self_ty)? else {
                self.unsupplied.insert(key);
                return Ok(None);
            };
            // Register the whole family before any body is scanned: directories
            // call field/variant factories, which also have no source body.
            for body in bodies {
                self.out
                    .supplied
                    .entry((body.item, self_ty))
                    .or_insert_with(|| Arc::new(body));
            }
        }
        let args = self.pool.list(&[&[self_ty], targs].concat());
        let key = self.push(method, Sub::Body(0), args, parent)?;
        Ok(Some(self.instance_target(key, method, args)))
    }

    /// A `Copy` type's fallback `Clone` (`ref.clone.copy`): the ordinary
    /// std body `copy_clone` at the type, as rustc's builtin `Clone`
    /// candidates lower to a copy shim. `None` for any other trait.
    fn copy_clone_target(
        &mut self,
        trait_: DefId,
        self_ty: Ty,
        parent: InstId,
    ) -> StageResult<Option<CallTarget>> {
        let copy_clone = self.env.copy_clone();
        if trait_ != self.env.decls().sealed().clone || copy_clone == DefId::NONE {
            return Ok(None);
        }
        self.target(copy_clone, self.pool.list(&[self_ty]), parent)
            .map(Some)
    }

    /// A call of `dbg_printer`, `debug_texts`, `wire_put`, `wire_take`,
    /// `remote`, `serve`, `unique`, `build_id` or `is_copy`, whose body the compiler writes at
    /// the exact argument (`ProgramEnv::dbg_body`): an instance keyed like
    /// any other, with no A1 class, since the body reads the type's
    /// declaration.
    fn dbg_target(
        &mut self,
        def: DefId,
        key: &str,
        args: TyList,
        parent: InstId,
    ) -> StageResult<CallTarget> {
        // `build_id` alone has no type argument: one body per build.
        let ty = (self.pool.list_items(args).first().copied()).unwrap_or(Ty::VOID);
        if !self.out.supplied.contains_key(&(def, ty)) {
            // A class placeholder or a type parameter has no declaration to
            // print: its text is implementation-defined (`module.dbg.value.generic`).
            let holds = match key {
                "dbg_printer" => self.implements_debug(ty),
                "is_copy" => self.implements_copy(ty),
                _ => false,
            };
            let body = self.env.dbg_body(def, key, ty, holds)?;
            self.out.supplied.insert((def, ty), Arc::new(body));
        }
        // `step_sent`'s one body serves every row of its code.
        let inst = rowless(self.pool, self.env, def, args);
        let key = self.push(def, Sub::Body(0), inst, parent)?;
        Ok(self.instance_target(key, def, args))
    }

    /// Whether the concrete `ty` implements `Debug`, bounds included.
    fn implements_debug(&mut self, ty: Ty) -> bool {
        if is_class_ref(self.pool, ty) {
            return false;
        }
        // A tuple's `Debug` is a template that checks its elements only when
        // it is instantiated, so the elements decide here.
        if let TyData::Adt(AdtId::Product { .. }, args) = self.pool.get(ty) {
            let parts = self.pool.list_items(args).to_vec();
            return parts.into_iter().all(|t| self.implements_debug(t));
        }
        let debug = self.env.debug_trait();
        self.select(debug, ty, TyList::EMPTY, None).is_ok()
    }

    /// Whether the concrete `ty` is `Copy` (`ref.copy.marker`), the
    /// answer of `std.rt.is_copy[ty]` (`module.rt.ptr.is-copy`). A class
    /// placeholder stands for a move-only argument (A1), so it is not.
    fn implements_copy(&mut self, ty: Ty) -> bool {
        if is_class_ref(self.pool, ty) {
            return false;
        }
        let copy = self.env.decls().sealed().copy;
        self.select(copy, ty, TyList::EMPTY, None).is_ok()
    }

    /// Records the ordinary method instance that release glue calls for a
    /// concrete type implementing `std.rt.Drop`, and for each type its
    /// fields and payloads hold, at any depth. Absence of an impl is the
    /// common case, just as it is for the optional `Debug` specialization.
    /// The types are visited in depth-first preorder, fields in order, off
    /// an explicit stack: a chain of 1,500 structs each holding the next
    /// costs no native stack depth (#2423). Cost: each distinct type once.
    fn note_drop(&mut self, ty: Ty, parent: InstId) -> StageResult<()> {
        let mut stack = vec![ty];
        while let Some(ty) = stack.pop() {
            if !self.drop_checked.insert(ty) {
                continue;
            }
            // ruled out: module.rt.drop.not-copy requires a declaration; payloads follow below.
            if self.pool.adt(ty).is_some()
                && let Some((trait_, method)) = self.env.drop_items()
                && self.select(trait_, ty, TyList::EMPTY, None).is_ok()
            {
                // Drop glue reaches the parts of a type the parent holds:
                // a step that grows only when a part nests deeper.
                let step = std::mem::replace(&mut self.step, layout::Step::Part);
                let target = self.method_target(trait_, method, ty, &[], None, parent);
                self.step = step;
                let target = target?;
                if target.kind != TargetKind::Instance {
                    return err("a `std.rt.Drop` implementation without an hd body");
                }
                self.out.drop_glue.insert(ty, target.key);
            }
            if let TyData::Adt(def, args) = self.pool.get(ty) {
                let children = layout::enum_variants(self.pool, self.env, def, args)
                    .unwrap_or_else(|| {
                        vec![layout::product_fields(self.pool, self.env, def, args)]
                    });
                // Reversed, so the first field is visited first.
                stack.extend(children.into_iter().flatten().rev());
            }
        }
        Ok(())
    }

    /// A call of a method the compiler lowers per self type: a sealed
    /// trait's (§3.9), or a body-less method of a built-in family.
    fn builtin_target(&self, method: DefId, self_ty: Ty, targs: &[Ty]) -> CallTarget {
        CallTarget {
            key: Hash128(0),
            item: method,
            args: TyList::EMPTY,
            ret: subst(
                self.pool,
                self.env,
                method,
                self.pool.list(&[&[self_ty], targs].concat()),
                self.env.ret(method).unwrap_or(Ty::VOID),
            ),
            kind: TargetKind::Builtin {
                self_ty,
                op: self.env.builtin(method),
            },
            lends: 0,
        }
    }

    /// `t` with an outer nominal newtype erased to its base: `None` when
    /// `t` is no newtype. Derived-newtype adapters forward to the base
    /// implementation, so with erased newtypes calls use the base method
    /// directly (no adapter instance).
    fn erase_self_ty(&self, t: Ty) -> Option<Ty> {
        let base = crate::layout::strip_newtype(self.pool, self.env, t);
        (base != t).then_some(base)
    }

    /// The target of a trait method at a concrete self type: the impl's
    /// method, the trait's default body, or a built-in lowering.
    fn method_target(
        &mut self,
        trait_: DefId,
        method: DefId,
        self_ty: Ty,
        targs: &[Ty],
        choice: Option<DefId>,
        parent: InstId,
    ) -> StageResult<CallTarget> {
        let key = (method, self_ty, self.pool.list(targs), choice);
        if let Some(hit) = self.methods.get(&key) {
            return Ok(hit.clone());
        }
        let target = self.resolve_method(trait_, method, self_ty, targs, choice, parent)?;
        if target.kind == TargetKind::Instance && self.target_ids.contains_key(&target.key) {
            self.methods.insert(key, target.clone());
        }
        Ok(target)
    }

    fn resolve_method(
        &mut self,
        trait_: DefId,
        method: DefId,
        self_ty: Ty,
        targs: &[Ty],
        choice: Option<DefId>,
        parent: InstId,
    ) -> StageResult<CallTarget> {
        let n_trait = self.env.trait_arity(trait_);
        let trait_args = self.pool.list(&targs[..n_trait.min(targs.len())]);
        let method_args = &targs[n_trait.min(targs.len())..];
        let (impl_, impl_args) = match self.select(trait_, self_ty, trait_args, choice)? {
            Picked::Impl(d, a) => (d, a),
            Picked::StructuralClone => {
                // A nominal newtype has the representation of its base.
                // A written implementation on the wrapper won selection
                // before this fallback.
                if let Some(base) = self.erase_self_ty(self_ty) {
                    return self.method_target(trait_, method, base, targs, None, parent);
                }
                let (templates, _) = self.env.private_templates();
                let Some(&(body, _, _)) = templates
                    .iter()
                    .find(|&&(_, of, tr)| tr == trait_ && of == method)
                else {
                    return err("the standard Clone template is missing");
                };
                return self.target(body, self.pool.list(&[self_ty]), parent);
            }
            Picked::Builtin => {
                if let Some(t) = self.copy_clone_target(trait_, self_ty, parent)? {
                    return Ok(t);
                }
                if let Some(t) = self.supplied_target(method, self_ty, targs, parent)? {
                    return Ok(t);
                }
                return Ok(self.builtin_target(method, self_ty, targs));
            }
        };
        // A derived implementation on a nominal newtype forwards to the
        // base type's implementation: erase and select there, collecting
        // no adapter instance. Hand-written methods on newtypes keep
        // their bodies.
        if self.env.is_derived_newtype_impl(impl_)
            && let Some(base) = self.erase_self_ty(self_ty)
        {
            return self.method_target(trait_, method, base, targs, None, parent);
        }
        let found = self.env.impl_method(impl_, method);
        match found {
            Some(m) if self.env.has_body(m) => {
                let mut all = impl_args;
                all.extend_from_slice(method_args);
                self.target(m, self.pool.list(&all), parent)
            }
            Some(m) => Ok(CallTarget {
                item: m,
                kind: TargetKind::Builtin {
                    self_ty,
                    op: self.env.builtin(m),
                },
                ..self.builtin_target(method, self_ty, targs)
            }),
            None => {
                let mut all = vec![self_ty];
                all.extend_from_slice(targs);
                self.target(method, self.pool.list(&all), parent)
            }
        }
    }

    /// Build a concrete vtable DAG with rustc's visited, explicit-stack
    /// traversal (`prepare_vtable_segments`; see `dyn_graph`). Each node's
    /// slots and ordered edges are built once, even across coercion sites.
    /// The coercing instance `parent` takes the table's final digest
    /// once every slot is resolved ([`Cx::fold_slot_facts`]).
    fn vtable(
        &mut self,
        trait_: DefId,
        trait_args: TyList,
        from: Ty,
        parent: InstId,
    ) -> StageResult<VTableId> {
        struct Frame {
            key: (Ty, DefId, TyList),
            supers: Vec<Ty>,
            parents: Vec<VTableId>,
        }
        work::dyn_collect(1);
        let frame = |key: (Ty, DefId, TyList)| Frame {
            key,
            supers: dyn_graph::direct_supers(self.pool, self.env, key.1, key.2, key.0),
            parents: Vec::new(),
        };
        let root = (from, trait_, trait_args);
        let mut stack = Vec::new();
        if !self.vtables.contains_key(&root) {
            stack.push(frame(root));
        }
        while let Some(mut current) = stack.pop() {
            let key = current.key;
            if let Some(&sup) = current.supers.get(current.parents.len()) {
                work::dyn_collect(1);
                let TyData::TraitValue { def, args, .. } = self.pool.get(sup) else {
                    return err("a supertrait that is not a trait");
                };
                let next = (from, def, args);
                if let Some(&id) = self.vtables.get(&next) {
                    current.parents.push(id);
                    stack.push(current);
                } else {
                    // ruled out: a cycle, by `trait.super.acyclic` in hd_resolve.
                    let supers = dyn_graph::direct_supers(self.pool, self.env, def, args, from);
                    stack.push(current);
                    stack.push(Frame {
                        key: next,
                        supers,
                        parents: Vec::new(),
                    });
                }
                continue;
            }
            let (node, pending) = self.vtable_node(key.1, key.2, from, parent, current.parents)?;
            let id = VTableId(self.out.vtables.len());
            self.out.vtables.push(node);
            self.vtables.insert(key, id);
            for (m, slot) in pending {
                self.pending
                    .entry(m)
                    .or_default()
                    .push(PendingSlot { vtable: id, ..slot });
            }
        }
        let id = self.vtables[&root];
        self.table_users.push((parent, id));
        Ok(id)
    }

    /// The nonrecursive part of one DAG node, and its slots whose methods
    /// no call through a trait value has named yet, left for
    /// [`Cx::note_dyn`]. Cost: its own method slots plus direct parent
    /// edges; parent digests are constant-sized.
    fn vtable_node(
        &mut self,
        trait_: DefId,
        trait_args: TyList,
        from: Ty,
        parent: InstId,
        parents: Vec<VTableId>,
    ) -> StageResult<(VTable, Vec<(DefId, PendingSlot)>)> {
        work::dyn_collect(1);
        let mut reps = StableHasher::new("dyn-vtable-node");
        let (pool, env) = (self.pool, self.env);
        let is_ref = |t: Ty| matches!(pool.get(t), TyData::Ref { .. });
        let takes_ref = |d: DefId| {
            env.params(d)
                .and_then(|ps| ps.first().copied())
                .is_some_and(is_ref)
        };
        // A payload that is a reference to `S` dispatches to `S`'s own
        // implementation (`RefToTraitValue`), except for a sealed trait,
        // which the compiler answers at the reference type itself.
        let inner = match pool.get(from) {
            TyData::Ref { inner, .. } => Some(inner),
            _ => None,
        }
        .filter(|_| !env.decls().sealed().supplies(trait_));
        reps.u8(u8::from(inner.is_some()));
        let mut slots = Vec::new();
        let mut recv = Vec::new();
        let mut pending = Vec::new();
        let methods = slot_methods(env, trait_);
        reps.u64(methods.len() as u64);
        for (slot, m) in methods.into_iter().enumerate() {
            work::dyn_collect(1);
            let (self_ty, r) = match inner {
                // The slot ABI follows the trait declaration. An impl for
                // a reference can lower a value receiver to that reference
                // type without making the slot a reference receiver.
                Some(s) if takes_ref(m) => (s, SlotRecv::Payload),
                Some(s) => (s, SlotRecv::ReadThrough),
                // A slot whose body the compiler supplies, such as
                // `runtime_type`'s `RuntimeType` helper, reads no payload,
                // so a reference receiver needs none.
                None => (from, SlotRecv::Payload),
            };
            let at = PendingSlot {
                vtable: VTableId(usize::MAX),
                slot,
                trait_,
                trait_args,
                self_ty,
                parent,
            };
            reps.u8(r as u8);
            recv.push(r);
            if !slot_kept(env, self.out.all_slots, &self.out.dyn_methods, trait_, m) {
                // No call reads this slot yet: its target, and the
                // instance that fills it, wait for one ([`Cx::note_dyn`]).
                reps.hash(env.path_hash(m));
                slots.push(None);
                pending.push((m, at));
                continue;
            }
            let t = self.slot_target(m, &at)?;
            reps.hash(t.key);
            reps.u8(env.return_loan_parameter(t.item, t.args).unwrap_or(u8::MAX));
            slots.push(Some(t));
        }
        reps.u64(parents.len() as u64);
        for id in &parents {
            reps.hash(self.out.vtables[id.0].digest);
        }
        let node = VTable {
            trait_,
            slots,
            recv,
            parents,
            digest: reps.finish(),
        };
        Ok((node, pending))
    }

    /// The target of method `m`'s slot `at`: its implementation at the
    /// slot's type, which this pushes.
    fn slot_target(&mut self, m: DefId, at: &PendingSlot) -> StageResult<CallTarget> {
        let pool = self.pool;
        let targs = pool.list_items(at.trait_args);
        // ruled out: a user reference receiver without a reference payload,
        // by trait.dyn.ref.written. Sealed compiler-supplied methods need none.
        self.method_target(at.trait_, m, at.self_ty, targs, None, at.parent)
    }

    /// Records that scanned code calls trait method `m` through a trait
    /// value ([`Target::Dyn`]), and fills every table slot of `m` built
    /// before this first call, pushing the implementations they name.
    /// This is rapid type analysis's other half (Bacon and Sweeney, 1996;
    /// Go's linker `deadcode` keeps an interface method of a converted type
    /// only once some call names it): a table built later resolves `m` at
    /// once. Cost: each pending slot is resolved once, so all calls cost
    /// O(total slots of built tables) besides their targets.
    fn note_dyn(&mut self, m: DefId) -> StageResult<()> {
        if !self.out.dyn_methods.insert(m) {
            return Ok(());
        }
        for at in self.pending.remove(&m).unwrap_or_default() {
            work::dyn_slot(1);
            let t = self.slot_target(m, &at)?;
            self.out.vtables[at.vtable.0].slots[at.slot] = Some(t);
            self.late_slots.push((at.vtable, at.slot, m));
        }
        for args in self.host_pending.remove(&m).unwrap_or_default() {
            let t = self.target(m, args, InstId::NONE)?;
            (self.out.host_defaults).insert((m, self.pool.list_items(args)[0]), t);
        }
        Ok(())
    }

    /// Records that instance `id`'s code may read the table layout of the
    /// trait a value of type `t` carries: `t` itself, through references,
    /// or each key of a function value's row. A dynamic call's slot, a
    /// parent pointer's offset, a row adapter's or a downcast's path all
    /// start at such a value or key.
    fn note_slot_user(&mut self, id: InstId, t: Ty) {
        let pool = self.pool;
        let mut t = layout::strip_newtype(pool, self.env, t);
        while let TyData::Ref { inner, .. } = pool.get(t) {
            t = inner;
        }
        match pool.get(t) {
            TyData::TraitValue { def, .. } => self.slot_users.push((id, def)),
            TyData::Closure { sig, .. } => self.note_slot_user(id, sig),
            TyData::Fn { row, .. } => {
                for k in pool.row_data(row).keys {
                    if let TyData::TraitValue { def, .. } = pool.get(k) {
                        self.slot_users.push((id, def));
                    }
                }
            }
            // A value of any other type is neither a trait value nor a
            // function value, so code reads no trait table through it.
            // `Ref` is stripped above.
            TyData::Prim(_)
            | TyData::Never
            | TyData::Poison
            | TyData::Adt(..)
            | TyData::Opaque { .. }
            | TyData::Param(_)
            | TyData::Const(_)
            | TyData::Assoc { .. }
            | TyData::Ref { .. }
            | TyData::Infer(_)
            | TyData::Canon(_)
            | TyData::Row(_)
            | TyData::Context(_) => {}
        }
    }

    /// Folds the program's final slot facts into each instance's
    /// `callee_reps`, which every code key holds
    /// (`docs/compiler/tiering.md` §6.4): which slots a trait keeps depends
    /// on calls in other instances, so no instance's own scan can hash it.
    /// An instance takes, per trait it recorded ([`Cx::note_slot_user`]),
    /// the kept slots of that trait and of every supertrait, and per table
    /// it built, the table's final digest, slots resolved late included.
    ///
    /// Cost: one visit per table, per trait of a recorded supertrait DAG
    /// (memoized; an explicit stack, as `reach_hash`), and per record, so
    /// linear in the program's tables, traits and scanned types, plus a
    /// sort of each instance's own records.
    fn fold_slot_facts(&mut self) {
        let env = self.env;
        let mut finals: Vec<Hash128> = Vec::with_capacity(self.out.vtables.len());
        for node in &mut self.out.vtables {
            work::dyn_fold(1);
            let mut h = StableHasher::new("dyn-vtable-final");
            h.hash(node.digest);
            for slot in &node.slots {
                match slot {
                    Some(t) => {
                        h.u8(1);
                        h.hash(t.key);
                        h.u8(env.return_loan_parameter(t.item, t.args).unwrap_or(u8::MAX));
                    }
                    None => h.u8(0),
                }
            }
            // Parents precede their children (`Collected::vtables`).
            for p in &node.parents {
                h.hash(finals[p.0]);
            }
            node.digest = h.finish();
            finals.push(node.digest);
        }
        // Each instance's facts are a set, hashed sorted, as rustc hashes
        // an unordered collection: the scan records a row's keys in type
        // number order, which a warm build that decodes the row's module
        // numbers differently, and an order-dependent hash missed its
        // stored units (#2826).
        let mut layouts: HashMap<DefId, Hash128> = HashMap::default();
        let mut folds: HashMap<InstId, [Vec<Hash128>; 2]> = HashMap::default();
        for &(id, def) in &std::mem::take(&mut self.slot_users) {
            work::dyn_fold(1);
            let layout = self.slot_layout(def, &mut layouts);
            folds.entry(id).or_default()[0].push(layout);
        }
        for &(id, vt) in &std::mem::take(&mut self.table_users) {
            work::dyn_fold(1);
            folds.entry(id).or_default()[1].push(finals[vt.0]);
        }
        self.out.slot_facts = vec![Hash128(0); self.out.callee_reps.len()];
        for (id, sets) in folds {
            let mut fold = StableHasher::new("slot-facts-v2");
            for mut set in sets {
                set.sort_stable();
                set.dedup();
                fold.len(set.len());
                for h in set {
                    fold.hash(h);
                }
            }
            // ruled out: an absent instance; collect extends callee_reps to
            // table.len() immediately before folding these recorded users.
            let reps = &mut self.out.callee_reps[id.idx()];
            let facts = fold.finish();
            self.out.slot_facts[id.idx()] = facts;
            let mut h = StableHasher::new("callee-reps-folded");
            h.hash(*reps);
            h.hash(facts);
            *reps = h.finish();
        }
    }

    /// The hash of the slots trait `root` and each of its supertraits keep
    /// ([`Collected::slots`]), which fix every table offset of its values:
    /// a Merkle hash over the supertrait DAG, post-order on an explicit
    /// stack and memoized per trait in `memo`.
    fn slot_layout(&self, root: DefId, memo: &mut HashMap<DefId, Hash128>) -> Hash128 {
        let (pool, env) = (self.pool, self.env);
        // ruled out: a cycle, by `trait.super.acyclic` in hd_resolve.
        let supers = |d: DefId| {
            let supers = (env.decls().supertraits(d).iter())
                // ruled out: a non-trait supertype. Resolver::supers_of
                // produces only trait-value types (trait.super.bound).
                .map(|&s| pool.trait_value_parts(s).0)
                .collect();
            ((), supers)
        };
        merkle(root, memo, supers, |d, (), parents, memo| {
            work::dyn_fold(1);
            let mut h = StableHasher::new("slot-layout");
            let kept = self.out.slots(env, d);
            h.len(kept.len());
            for m in kept {
                h.hash(env.path_hash(m));
            }
            h.len(parents.len());
            for p in parents {
                h.hash(memo[p]);
            }
            h.finish()
        })
    }

    /// The parameters of `def` a known value is worth specializing on, by
    /// its plan as a callee (`BodyPlan::spec_params`), of the body
    /// collection's analyses read (`ProgramEnv::shape_body`).
    fn spec_params(&mut self, def: DefId) -> Option<Vec<bool>> {
        if let Some(hit) = self.spec_params.get(&def) {
            return hit.clone();
        }
        let (planner, env) = (self.planner, self.env);
        // closure_spec never specializes an intrinsic. Asking for its
        // shape first would inline and own the placeholder body just to
        // discard the plan. Cache the negative answer per item (#3342).
        let params = if env.intrinsic(def).is_some() {
            None
        } else {
            env.shape_body(def)
                .and_then(|body| planner.plan(def, body, env))
                .and_then(|plan| plan.spec_params.clone())
        };
        self.spec_params.insert(def, params.clone());
        params
    }

    /// How many specializations nest at `id`: 0 for a plain instance, else
    /// one more than at the instance that requested it. A sub-body that
    /// carries its instance's known closures (rule 3) is part of that
    /// instance, not one more.
    fn copy_depth(&self, mut id: InstId) -> u32 {
        let table = &self.out.table;
        let mut d = 0;
        while id != InstId::NONE && !table.known[id.idx()].is_empty() {
            d += u32::from(table.sub[id.idx()] == Sub::Body(0));
            id = table.parent[id.idx()];
        }
        d
    }

    /// Collection rule 2 of `crates/hd_opt/DESIGN.md` (optimization pipelines) §2.2, specialization, at the
    /// call `at.at` of `def`: the instance of `def` specialized on the
    /// known closures the call passes for the parameters the callee's plan
    /// marks (`spec_params`). An argument is a known closure when its
    /// source is an instruction whose target is a closure's code instance,
    /// or a parameter the scanned instance is specialized on: a copy that
    /// passes it to itself finds itself. Its type must be the parameter's
    /// at the copy's arguments. A copy past the planner's `spec_depth`, or
    /// no known closure, leaves the plain instance.
    ///
    /// A call outside the instance's own sub-body that passes a parameter
    /// on is skipped: this instance never emits it, and the sub-body that
    /// does may be a copy that resolves it to itself.
    fn copy_target(
        &mut self,
        at: &Site<'_>,
        def: DefId,
        targs: TyList,
        id: InstId,
    ) -> StageResult<Specialize> {
        let Some(marked) = self.spec_params(def) else {
            return Ok(Specialize::Plain);
        };
        let (pool, env) = (self.pool, self.env);
        let params = env.params(def).unwrap_or_default();
        let body = at.body;
        let rec = body.record(body.data[at.at][1]);
        let args = &rec[..rec.len().saturating_sub(3)];
        if args.len() != marked.len()
            || params.len() != marked.len()
            || at.sources.len() != args.len()
        {
            return Ok(Specialize::Plain);
        }
        let mut found = Vec::new();
        for (p, (&w, &source)) in args.iter().zip(at.sources).enumerate() {
            if !marked[p] {
                continue;
            }
            match source {
                Some(Source::Made(m)) => {
                    if let Some(&Target::Closure(k)) = at.calls.get(&m) {
                        found.push((p, k, w));
                    }
                }
                Some(Source::Param(q)) => {
                    if !at.own {
                        return Ok(Specialize::Skip);
                    }
                    if let Some(&(_, k)) = at.known.iter().find(|k| k.0 == q) {
                        found.push((p, k, w));
                    }
                }
                None => {}
            }
        }
        if found.is_empty() {
            return Ok(Specialize::Plain);
        }
        let cargs = self.classify(def, pool.list_items(targs));
        let (item, iargs) = (self.out.table.item[id.idx()], self.out.table.args[id.idx()]);
        let known: Vec<(u32, Hash128)> = found
            .into_iter()
            .filter(|&(p, _, w)| {
                subst(pool, env, def, cargs, params[p])
                    == subst(
                        pool,
                        env,
                        item,
                        iargs,
                        body.value_ty(w).unwrap_or(Ty::POISON),
                    )
            })
            .map(|(p, k, _)| (hd_tir::ir::u32_of(p), k))
            .collect();
        if known.is_empty()
            || (self
                .out
                .table
                .get_known(def, Sub::Body(0), rowless(pool, env, def, cargs), &known)
                .is_none()
                && self.copy_depth(id) >= self.planner.spec_depth())
        {
            return Ok(Specialize::Plain);
        }
        let inst = rowless(pool, env, def, cargs);
        let key = self.push_known(def, Sub::Body(0), inst, &known, id)?;
        let ret = env.ret(def).unwrap_or(Ty::VOID);
        // As in `target`: keyed at the open row, called at the call's rows.
        Ok(Specialize::Copy(CallTarget {
            key,
            item: def,
            args: cargs,
            ret: subst(pool, env, def, cargs, ret),
            kind: TargetKind::Instance,
            lends: 0,
        }))
    }

    /// What a code entry reads of a call's target: the callee's identity,
    /// instance and signature (walking skeleton, SK-3).
    /// The key is call-specific (e.g. promoted and ordinary copies).
    /// Only the substituted signature is shared. Builtins can have the
    /// same empty argument list and different result types.
    fn hash_target(&mut self, t: &CallTarget, reps: &mut StableHasher) {
        reps.hash(t.key);
        let (pool, env, memo) = (self.pool, self.env, &mut self.canons);
        let sig = self
            .signatures
            .entry((t.item, t.args, t.ret))
            .or_insert_with(|| {
                let mut h = StableHasher::new("callee-signature-v1");
                let ph = |d: DefId| env.path_hash(d);
                h.hash(ph(t.item));
                h.hash(canon(pool, &ph, memo, t.ret));
                let params = env.params(t.item).unwrap_or_default();
                h.len(params.len());
                for p in params {
                    h.hash(canon(pool, &ph, memo, subst(pool, env, t.item, t.args, p)));
                }
                let bounds = env.bounded(t.item).unwrap_or_default();
                h.len(bounds.len());
                for b in bounds {
                    h.u8(u8::from(b));
                }
                for k in env.row_keys(t.item, t.args) {
                    h.hash(canon(pool, &ph, memo, k));
                }
                h.finish()
            });
        reps.hash(*sig);
    }

    /// What an item body's code reads of its own signature, which its TIR
    /// does not hold: its parameter and result layouts, whether it
    /// suspends, and its row's keys, which are its provider parameters
    /// (`crates/hd_mono/DESIGN.md` §12.4). Two programs may give one item path one body
    /// under two rows, as `fn read() -> i32 $ Clock: 42` and
    /// `fn read() -> i32 $ Clock + Logger: 42`, and must not share code.
    fn hash_signature(&mut self, item: DefId, args: TyList, reps: &mut StableHasher) {
        let (pool, env) = (self.pool, self.env);
        let s = |t: Ty| subst(pool, env, item, args, t);
        let mut types: Vec<Ty> = env.params(item).unwrap_or_default();
        types.extend(env.ret(item));
        for t in types {
            reps.hash(layout_hash(
                pool,
                env,
                s(t),
                &mut self.canons,
                (&mut self.layouts, &mut self.reaches),
            ));
        }
        reps.u8(env.return_loan_parameter(item, args).unwrap_or(u8::MAX));
        reps.u8(u8::from(env.suspends(item)));
        // A row parameter's context is a parameter too.
        reps.u8(u8::from(has_row_params(env, item)));
        let ph = |d: DefId| env.path_hash(d);
        for k in env.row_keys(item, args) {
            reps.hash(canon(pool, &ph, &mut self.canons, k));
        }
    }

    /// A function reference's adapter (`crates/hd_mono/DESIGN.md` §13.11): its one call,
    /// of the item at the instance's arguments, recorded as instruction
    /// 0. A trait member's arguments are `[Self, trait args..., own...]`,
    /// and its implementation is selected at that `Self` (the reference
    /// carries no evidence choice).
    fn drain_adapter(&mut self, id: InstId) -> StageResult<()> {
        let (item, args) = (self.out.table.item[id.idx()], self.out.table.args[id.idx()]);
        // An adapter has no TIR, so no instruction to point at.
        self.at = None;
        let (pool, env) = (self.pool, self.env);
        let mut reps = StableHasher::new("callee-reps");
        let s = |t: Ty| subst(pool, env, item, args, t);
        let mut types: Vec<Ty> = env.params(item).unwrap_or_default();
        types.extend(env.ret(item));
        for t in types {
            let t = s(t);
            reps.hash(layout_hash(
                pool,
                env,
                t,
                &mut self.canons,
                (&mut self.layouts, &mut self.reaches),
            ));
            note_data(pool, env, t, &mut self.out.data);
            self.note_slot_user(id, t);
        }
        for k in env.row_keys(item, args) {
            self.note_slot_user(id, k);
        }
        reps.u8(u8::from(env.suspends(item)));
        let t = match env.parent(item) {
            Some((trait_, _)) if env.impl_head(trait_).is_none() => {
                let all = pool.list_items(args);
                let Some((&self_ty, targs)) = all.split_first() else {
                    return err("a trait member reference without `Self`");
                };
                // At a trait-value `Self`, the adapter dispatches through
                // the receiver's table (trait.dyn.bound.reference-dispatch);
                // a member with no slot runs its default body at the
                // reference type (trait.dyn.bound.reference), as a call does.
                let dispatched = dispatches_through_table(pool, env, self_ty, trait_);
                if dispatched && runs_at_reference(pool, env, self_ty, trait_, item) {
                    Target::Call(self.target(item, args, id)?)
                } else if dispatched {
                    reps.hash(env.path_hash(item));
                    self.note_dyn(item)?;
                    self.dyn_shared.insert(item);
                    Target::Dyn
                } else {
                    Target::Call(self.method_target(trait_, item, self_ty, targs, None, id)?)
                }
            }
            _ => Target::Call(self.target(item, args, id)?),
        };
        if let Target::Call(c) = &t {
            self.hash_target(c, &mut reps);
        }
        // A target emission lowers at each call is called from a body of
        // one `Call` (§13.11), which goes through the ownership passes as
        // every other body does.
        if !matches!(&t, Target::Call(c) if c.kind == TargetKind::Instance && !env.transfer_adapter(c.item, c.args))
        {
            let body = adapter_call_body(pool, env, item, args, &t)?;
            let body = env.own_generated(body)?;
            self.out.instance_bodies.insert(id, Arc::new(body));
        }
        Sub::Adapter.hash_into(&mut reps);
        if self.out.calls.len() <= id.idx() {
            self.out.calls.resize_with(id.idx() + 1, HashMap::default);
            self.out.callee_reps.resize(id.idx() + 1, Hash128(0));
        }
        self.out.calls[id.idx()] = HashMap::from_iter([(0, t)]);
        self.out.callee_reps[id.idx()] = reps.finish();
        Ok(())
    }

    /// `ProgramEnv::local_scopes` of `owner`, once per build.
    fn local_scopes(&mut self, owner: DefId) -> LocalScopes {
        let scopes = self.local_scopes.entry(owner);
        scopes
            .or_insert_with(|| Arc::new(self.env.local_scopes(owner)))
            .clone()
    }

    /// `item`'s instance body at `args` (`ProgramEnv::instance_body`),
    /// once per build.
    fn item_body(&mut self, item: DefId, args: TyList) -> StageResult<Option<Arc<Body>>> {
        if let Some(hit) = self.item_bodies.get(&(item, args)) {
            return Ok(hit.clone());
        }
        let body = self.env.instance_body(item, args)?;
        self.item_bodies.insert((item, args), body.clone());
        Ok(body)
    }

    /// The plan of `body`, the body of `def` or the one supplied for it at
    /// self type `supplied`: asked of the planner once per build.
    fn plan(&mut self, def: DefId, supplied: Option<Ty>, body: &Body) -> Option<Arc<BodyPlan>> {
        let (planner, env) = (self.planner, self.env);
        self.plans
            .entry((def, supplied))
            .or_insert_with(|| planner.plan(def, body, env))
            .clone()
    }

    /// cost: one proof per distinct body/context, linear in its rows and
    /// referenced operand/projection words, shared by closure instances.
    /// Body storage is retained throughout collection.
    fn fact_values(
        &mut self,
        body: &Body,
        id: InstId,
        retained: Option<Arc<Body>>,
    ) -> Arc<Vec<facts::Origin>> {
        let context = self
            .fact_contexts
            .get(&id)
            .copied()
            .unwrap_or(facts::UNKNOWN);
        self.fact_proof(body, context, retained, &[])
    }

    fn fact_proof(
        &mut self,
        body: &Body,
        context: facts::Origin,
        retained: Option<Arc<Body>>,
        concrete: &[(u32, Ty)],
    ) -> Arc<Vec<facts::Origin>> {
        let Some(source_env) = self.env.fact_proof_env() else {
            return Arc::default();
        };
        let key = (std::ptr::from_ref(body) as usize, context);
        if let Some(values) = self.fact_proofs.get(&key) {
            return values.clone();
        }
        if let Some(body) = retained {
            self.fact_body_storage.push(body);
        }
        let params = self.fact_origins.fields(context).to_vec();
        let mut values = {
            facts::prepare_sources(
                &mut self.fact_origins,
                &mut self.fact_sources,
                source_env,
                body,
            );
            let shapes = source_env.inlined_fact_shapes();
            if !concrete.is_empty()
                || params.iter().any(|&p| p != facts::UNKNOWN)
                || facts::starts_fact_list(body, &shapes)
                || facts::factory_calls(body).iter().any(|k| {
                    self.fact_sources
                        .get(k)
                        .is_some_and(|&p| p != facts::UNKNOWN)
                })
            {
                self.fact_origins.analyze_loads(
                    self.pool,
                    &shapes,
                    &|ty| source_env.fact_type_hash(ty),
                    (body, Some(self.env)),
                    &params,
                    &self.fact_sources,
                )
            } else {
                Vec::new()
            }
        };
        // A proven indexed load can lower to pointer arithmetic before
        // collection. Keep its exact origin alongside ordinary factory
        // proofs, scoped to this body and its argument context.
        if !concrete.is_empty() {
            crate::work::fact_work(|work| work.proven_receivers += concrete.len() as u64);
        }
        for &(value, ty) in concrete {
            values[value as usize] = self
                .fact_origins
                .dynamic(&|t| source_env.fact_type_hash(t), ty);
        }
        let values = Arc::new(values);
        self.fact_proofs.insert(key, values.clone());
        values
    }

    fn drain_instance(&mut self, id: InstId) -> StageResult<()> {
        // Signature/generated requests have no instruction. Never inherit
        // the last row of the previously scanned instance.
        self.at = None;
        let (item, sub, args) = (
            self.out.table.item[id.idx()],
            self.out.table.sub[id.idx()],
            self.out.table.args[id.idx()],
        );
        let sub_body = match sub {
            Sub::Adapter => return self.drain_adapter(id),
            Sub::Body(k) => k,
        };
        let pool = self.pool;
        let env = self.env;
        // A compiler-supplied method's instance has no item body: its
        // TIR was generated at its self type (`supplied_target`).
        // `build_id`'s, which has no type argument, is keyed at `void`.
        let supplied = (pool.list_items(args).first().copied())
            .or_else(|| (args == TyList::EMPTY).then_some(Ty::VOID))
            .and_then(|t| Some((t, self.out.supplied.get(&(item, t))?.clone())));
        // An item's root instance asks for its body; each closure's code
        // instance shares its parent's, which made its environment. A direct
        // call of a known closure can request another specialization without
        // a Closure instruction creating that key. Obtain the same instantiated
        // item body for it. Cost: item_body memoizes once per (item, args).
        // A supplied method's or factory's instance body is its generated
        // body owned at the instance's arguments; any other intrinsic's
        // source body is a placeholder, never asked for, but a `std.simd`
        // intrinsic's, its reference body.
        if (env.intrinsic(item).is_none_or(|k| hd_tir::ir::simd_key(&k)) || supplied.is_some())
            && !self.out.instance_bodies.contains_key(&id)
            && let Some(body) = self.item_body(item, args)?
        {
            self.out.instance_bodies.insert(id, body);
        }
        // §13.4: the deepest type the item's source body writes closed,
        // which a request may name without growing by substitution. A
        // generic item's body as checked: owning it is its instances' work.
        let closed = if let Some(&d) = self.closed_depths.get(&item) {
            d
        } else {
            let d = env.shape_body(item).map_or(0, |b| {
                let mut seen = hd_base::HashSet::default();
                let mut deepest = 0;
                for &t in b.ty.iter().chain(&b.local_ty) {
                    if seen.insert(t) && !pool.has_param(t) {
                        deepest = deepest.max(self.depth_of(t));
                    }
                }
                deepest
            });
            self.closed_depths.insert(item, d);
            d
        };
        self.out.table.closed_depth[id.idx()] = closed;
        let instance_body = self.out.instance_bodies.get(&id).cloned();
        let Some(body) = instance_body
            .as_deref()
            .or_else(|| supplied.as_ref().map(|s| &*s.1))
            .or_else(|| env.body(item))
        else {
            return err("an instance whose item has no TIR");
        };
        let mut calls = HashMap::default();
        let retained = instance_body
            .clone()
            .or_else(|| supplied.as_ref().map(|s| s.1.clone()));
        let fact_values = self.fact_values(body, id, retained);
        let mut reps = StableHasher::new("callee-reps");
        let mut seen = hd_base::HashSet::default();
        // Argument promotion's facts of `body`, made once for its calls.
        let promotion = std::cell::OnceCell::new();
        // The values `body` loans exclusively, once a call asks.
        let exclusive_loans = std::cell::OnceCell::new();
        let s = |t: Ty| subst(pool, env, item, args, t);
        let mut signature = env.params(item).unwrap_or_default();
        signature.extend(env.ret(item));
        for ty in signature {
            self.note_drop(s(ty), id)?;
        }
        // Its provider context's keys, which a call's or row adapter's
        // projection to a supertrait key starts at.
        for k in env.row_keys(item, args) {
            self.note_slot_user(id, k);
        }
        let plan = if instance_body.is_some() {
            self.planner.plan(item, body, env)
        } else {
            self.plan(item, supplied.as_ref().map(|s| s.0), body)
        };
        let known = self.out.table.known[id.idx()].clone();
        // Each instruction's sub-body, where rules 2 and 3 ask whether an
        // instruction is in this instance's own sub-body.
        // A closure's code instance, `Sub::Body(k)` past the root, emits
        // only its own sub-body's instructions, so it scans only those:
        // scanning its whole item once per closure grows with the square
        // of a body holding many closures. Each nested closure is an
        // instance of its own, requested by its `Closure`.
        let own_sub = (sub_body != 0).then_some(u32::from(sub_body));
        let subs = (own_sub.is_some()
            || plan.as_ref().is_some_and(|p| !p.spec_args.is_empty())
            || !known.is_empty())
        .then(|| {
            let key = (std::ptr::from_ref(body) as usize, body.len());
            self.body_subs
                .entry(key)
                .or_insert_with(|| Arc::new(body.inst_subs()))
                .clone()
        });
        // Code under a `threads_reachable()` guard that does not run while
        // the program starts no thread is not built
        // (`module.rt.thread.reachable`); an instance that skipped some is
        // scanned again if a thread starts.
        let threads = self.out.threads;
        let scope = own_sub.zip(subs.as_ref().map(|s| s.as_slice()));
        let input = effects::Scan {
            instance: self.out.table.key[id.idx()],
            args,
            body,
            scope,
            threads,
        };
        let effects = match &mut self.effects {
            Some(store) => store.effects(input)?,
            None => input.recorded(
                || env.names(),
                |d| env.intrinsic(d).as_deref() == Some("threads_reachable"),
            ),
        };
        for Effect {
            at: ix,
            first,
            action,
        } in effects.rows
        {
            if action == Action::Dead {
                calls.insert(ix, Target::Dead);
                continue;
            }
            let i = ix as usize;
            // Implicit drop/slot requests belong to this row too, not the
            // previous row. A generated body's nodes are in no source file.
            self.at = Some(SourceAt::of(item, body, i))
                .filter(|at| supplied.is_none() && at.node != NodeIdx::NONE);
            let ty = s(body.ty[i]);
            if first && seen.insert(ty) {
                reps.hash(layout_hash(
                    pool,
                    env,
                    ty,
                    &mut self.canons,
                    (&mut self.layouts, &mut self.reaches),
                ));
                self.note_slot_user(id, ty);
                note_data(pool, env, ty, &mut self.out.data);
                self.note_drop(ty, id)?;
            }
            let [a, b] = body.data[i];
            match action {
                // `fn.closure.own-type`: a call of a value of a closure's own
                // type calls that closure's code, in every build.
                Action::CallValue
                    if let TyData::Closure {
                        item: owner,
                        sub: k,
                        args: at,
                        ..
                    } = pool.get(s(body.value_ty(a).unwrap_or(Ty::POISON))) =>
                {
                    let Ok(k) = u16::try_from(k) else {
                        return err("a closure type's sub-body past the sub-body limit");
                    };
                    // One in a generic local function names only the
                    // parameters in scope there; its instance is the
                    // lifted function's, keyed by [`lifted_args`].
                    let at = match self.local_scopes(owner).get(usize::from(k)) {
                        Some(around) if !around.is_empty() => {
                            let Some(at) =
                                lifted_args(pool, env, owner, at, around, (0, &[], TyList::EMPTY))
                            else {
                                return err("a closure type's argument outside its owner's");
                            };
                            at
                        }
                        _ => at,
                    };
                    let key = self.push_specialized(owner, Sub::Body(k), at, &[], &[], id)?;
                    reps.hash(key);
                    calls.insert(ix, Target::KnownClosure(key));
                }
                Action::Primitive => {
                    if let Some(op) = hd_tir::ir::PrimOp::from_u32(a)
                        && let Some(def) = env.float_operator(op, ty)
                    {
                        let target = self.target(def, TyList::EMPTY, id)?;
                        self.hash_target(&target, &mut reps);
                    }
                }
                Action::Call => {
                    let Some(c) = body.callee(i) else {
                        return err("a malformed callee record");
                    };
                    let t = match c {
                        Callee::Item { def, targs } => {
                            let targs: Vec<Ty> =
                                pool.list_items(targs).iter().copied().map(s).collect();
                            let targs = pool.list(&targs);
                            if self.crossing.is_some_and(|c| c.0 == def) {
                                let f = pool.list_items(targs).first().copied();
                                let number =
                                    self.note_crossing(body, i, f.unwrap_or(Ty::VOID), &calls)?;
                                let call = self.target(def, targs, id)?;
                                self.hash_target(&call, &mut reps);
                                reps.u64(number);
                                calls.insert(ix, Target::CrossingNumber { call, number });
                                continue;
                            }
                            if let Some(target) = self.default_target(body, i, def, targs, id)? {
                                self.hash_target(&target, &mut reps);
                                calls.insert(ix, Target::Call(target));
                                continue;
                            }
                            let sources = plan.as_ref().and_then(|p| p.spec_args_at(ix));
                            let copy = match (sources, &subs) {
                                (Some(sources), Some(subs)) => {
                                    let at = Site {
                                        body,
                                        at: i,
                                        sources,
                                        own: u32::from(sub_body) == subs[i],
                                        known: &known,
                                        calls: &calls,
                                    };
                                    self.copy_target(&at, def, targs, id)?
                                }
                                _ => Specialize::Plain,
                            };
                            match copy {
                                Specialize::Copy(t) => t,
                                Specialize::Plain => self.target(def, targs, id)?,
                                Specialize::Skip => continue,
                            }
                        }
                        Callee::TraitMethod {
                            trait_,
                            method,
                            self_ty,
                            targs,
                            choice,
                        } => {
                            let self_ty = s(self_ty);
                            let targs: Vec<Ty> =
                                pool.list_items(targs).iter().copied().map(s).collect();
                            // A member the compiler lowers at each call, at
                            // any receiver, a trait value included
                            // (an intrinsic member): its arguments are
                            // `[Self, method arguments...]`.
                            if let Some(key) = env.intrinsic(method) {
                                let t = CallTarget {
                                    key: Hash128(0),
                                    item: method,
                                    args: pool.list(&[&[self_ty], &targs[..]].concat()),
                                    ret: ty,
                                    kind: TargetKind::Intrinsic(key),
                                    lends: 0,
                                };
                                self.hash_target(&t, &mut reps);
                                calls.insert(ix, Target::Call(t));
                                continue;
                            }
                            // A call at a trait-value receiver goes
                            // through the value's table, whatever the
                            // checker chose: a bound at `T = dyn Tr`
                            // included (trait.dyn.bound.reference-dispatch).
                            if dispatches_through_table(pool, env, self_ty, trait_) {
                                // A method with no slot, under a bound at
                                // a trait value, or a by-value one at a
                                // reference: its default body at the
                                // reference type (trait.dyn.bound.reference).
                                if runs_at_reference(pool, env, self_ty, trait_, method) {
                                    let all = pool.list(&[&[self_ty], &targs[..]].concat());
                                    let t = self.target(method, all, id)?;
                                    self.hash_target(&t, &mut reps);
                                    calls.insert(ix, Target::Call(t));
                                    continue;
                                }
                                reps.hash(env.path_hash(method));
                                self.note_dyn(method)?;
                                let loaned = exclusive_loans
                                    .get_or_init(|| hd_tir::own::exclusive_loans(body));
                                let held = body.call_args(i).first().is_some_and(|&v| {
                                    loaned.binary_search(&v).is_ok()
                                        && behind_mut_pointer(pool, env, body, v, &s)
                                });
                                if !held {
                                    self.dyn_shared.insert(method);
                                }
                                calls.insert(ix, Target::Dyn);
                                continue;
                            }
                            let (private, structure) = env.private_templates();
                            let private_structure =
                                trait_ == structure && private.iter().any(|&(own, ..)| own == item);
                            // `dbg_structural`'s call of `DbgStructural.show`,
                            // and the codec's of `WireStructural`'s methods:
                            // the private template's method at the receiver.
                            let structural = private
                                .iter()
                                .find(|&&(_, of, tr)| {
                                    of == method && tr != env.decls().sealed().clone
                                })
                                .map(|&(own, ..)| own);
                            let supplied = match (choice.0, structural) {
                                (_, Some(own)) => {
                                    Some(self.target(own, pool.list(&[self_ty]), id)?)
                                }
                                _ if private_structure => {
                                    self.supplied_target(method, self_ty, &targs, id)?
                                }
                                (ChoiceKind::Builtin, _)
                                    if trait_ == env.decls().sealed().clone
                                        && choice.1
                                            != 1 + hd_types::solver::BuiltinImpl::Clone as u32 =>
                                {
                                    // Builtin evidence in generic code may only carry
                                    // the trait. Reselect once per concrete receiver.
                                    Some(
                                        self.method_target(
                                            trait_, method, self_ty, &targs, None, id,
                                        )?,
                                    )
                                }
                                (ChoiceKind::Builtin, _) => {
                                    match self.copy_clone_target(trait_, self_ty, id)? {
                                        Some(t) => Some(t),
                                        None => {
                                            self.supplied_target(method, self_ty, &targs, id)?
                                        }
                                    }
                                }
                                _ => None,
                            };
                            if let Some(t) = supplied {
                                t
                            } else {
                                let pick = match choice.0 {
                                    ChoiceKind::Impl => Some(DefId::from_raw(choice.1)),
                                    // ruled out: instantiate/fold_and_inline
                                    // rechoose concrete bound calls (owned
                                    // invariant 24), and trait-value receivers
                                    // already dispatched through their table
                                    // above. Neither needs another selection.
                                    ChoiceKind::Bound | ChoiceKind::TraitValue => {
                                        return Err(NotImplemented::bug(
                                            Stage::Collect,
                                            "an unresolved trait choice at a concrete receiver",
                                        ));
                                    }
                                    ChoiceKind::Builtin => {
                                        let name = env.path_hash(method);
                                        reps.hash(name);
                                        calls.insert(
                                            ix,
                                            Target::Call(CallTarget {
                                                key: Hash128(0),
                                                item: method,
                                                args: TyList::EMPTY,
                                                ret: ty,
                                                kind: TargetKind::Builtin {
                                                    self_ty,
                                                    op: env.builtin(method),
                                                },
                                                lends: 0,
                                            }),
                                        );
                                        continue;
                                    }
                                };
                                self.method_target(trait_, method, self_ty, &targs, pick, id)?
                            }
                        }
                    };
                    let t = match self.promoted_target(
                        (body, &promotion, &exclusive_loans),
                        i,
                        &t,
                        id,
                    )? {
                        Some(p) => p,
                        None => self.exclusive_target((body, &exclusive_loans), i, t, id)?,
                    };
                    let mut t = t;
                    if matches!(&t.kind, TargetKind::Intrinsic(key) if key == "downcast_ref")
                        && let Some(concrete) = body
                            .call_args(i)
                            .first()
                            .and_then(|&r| fact_values.get(r as usize))
                            .and_then(|&o| self.fact_origins.concrete(o))
                        && let Some(proof_env) = env.fact_proof_env()
                        && self.pool.list_items(t.args).first().is_some_and(|&want| {
                            concrete
                                == self
                                    .fact_origins
                                    .type_identity(&|ty| proof_env.fact_type_hash(ty), want)
                        })
                    {
                        // Internal call-target proof, not a source intrinsic:
                        // ownership and the ordinary downcast signature stay.
                        crate::work::fact_work(|w| w.proven_downcasts += 1);
                        t.kind = TargetKind::Intrinsic("downcast_ref_proven".into());
                        // A source factory can change the proof without changing
                        // this caller's body or the intrinsic's public signature.
                        reps.str("proven-dynamic-downcast-v1");
                    }
                    self.hash_target(&t, &mut reps);
                    calls.insert(ix, Target::Call(t));
                }
                // An omitted argument (`crates/hd_mono/DESIGN.md` §13.2 step 6, §13.13): the
                // default body's instance at the call's type arguments.
                Action::Default => {
                    let (Some(&d), Some(&l)) = (body.record(a).first(), body.record(a).get(1))
                    else {
                        return err("a malformed default call record");
                    };
                    let def = DefId::from_raw(d);
                    if let Some(bits) = env.body(def).and_then(scalar_constant) {
                        reps.u8(2);
                        reps.u64(bits);
                        calls.insert(ix, Target::ConstDefault(bits));
                        continue;
                    }
                    let targs: Vec<Ty> =
                        pool.list_items(TyList(l)).iter().copied().map(s).collect();
                    let t = self.target(def, pool.list(&targs), id)?;
                    let bracket = env.body(def).is_some_and(default_needs_bracket);
                    let owned = env.body(def).is_some_and(default_returns_new_object);
                    reps.u8(u8::from(bracket));
                    reps.u8(u8::from(owned));
                    self.hash_target(&t, &mut reps);
                    calls.insert(
                        ix,
                        Target::Default {
                            call: t,
                            bracket,
                            owned,
                        },
                    );
                }
                Action::Closure => {
                    let sub_k = u16::try_from(a).expect("subs");
                    // Collection rule 3 of `crates/hd_opt/DESIGN.md` (optimization pipelines) §2.2, carrying:
                    // a closure that a specialized instance creates carries
                    // the known closures for the parameters its plan lists,
                    // so those calls are direct there too. One outside the
                    // instance's own sub-body is never emitted here: the
                    // instance that emits it decides what it carries.
                    let carried: Vec<(u32, Hash128)> = match &subs {
                        Some(subs) if !known.is_empty() => {
                            if !matches!(sub, Sub::Body(k) if u32::from(k) == subs[i]) {
                                continue;
                            }
                            let listed = plan.as_ref().map_or(&[][..], |p| p.carry_at(ix));
                            known
                                .iter()
                                .filter(|&&(p, _)| listed.contains(&p))
                                .copied()
                                .collect()
                        }
                        _ => Vec::new(),
                    };
                    let defaults = self.out.table.defaults[id.idx()].clone();
                    // A generic local function's code is its sub-body at
                    // [`lifted_args`]; its body is the item's instance at those.
                    let at = if body.is_instantiation(i) {
                        let r = body.record(b);
                        let own: Vec<Ty> = pool
                            .list_items(TyList(r[3]))
                            .iter()
                            .map(|&t| s(t))
                            .collect();
                        let scopes = self.local_scopes(item);
                        let around = scopes
                            .get(usize::from(sub_k))
                            .map_or(&[][..], Vec::as_slice);
                        let Some(at) = lifted_args(
                            pool,
                            env,
                            item,
                            args,
                            around,
                            (
                                r[2],
                                &own,
                                TyList(r.get(4).copied().unwrap_or(TyList::EMPTY.0)),
                            ),
                        ) else {
                            return err("a local function's parameter outside its owner's");
                        };
                        at
                    } else {
                        args
                    };
                    let key =
                        self.push_specialized(item, Sub::Body(sub_k), at, &carried, &defaults, id)?;
                    let shared = if at == args {
                        instance_body.clone()
                    } else {
                        self.item_body(item, at)?
                    };
                    if let Some(body) = shared
                        && let Some(child) = self.out.table.get_with_defaults(
                            item,
                            Sub::Body(sub_k),
                            at,
                            &carried,
                            &defaults,
                        )
                    {
                        self.out.instance_bodies.entry(child).or_insert(body);
                        if at == args
                            && let Some(context) = self.fact_contexts.get(&id).copied()
                        {
                            self.fact_contexts.entry(child).or_insert(context);
                        }
                    }
                    calls.insert(ix, Target::Closure(key));
                }
                // A function reference is a closure whose code is the
                // adapter instance of the item at its substituted type
                // arguments (`crates/hd_mono/DESIGN.md` §13.11).
                Action::Adapter => {
                    let (Some(&d), Some(&l)) = (body.record(a).first(), body.record(b).first())
                    else {
                        return err("a malformed function reference record");
                    };
                    let targs: Vec<Ty> =
                        pool.list_items(TyList(l)).iter().copied().map(s).collect();
                    let pushed = pool.list(&targs);
                    let key = self.push(DefId::from_raw(d), Sub::Adapter, pushed, id)?;
                    calls.insert(ix, Target::Closure(key));
                }
                Action::VTable => {
                    let from = s(body.value_ty(a).unwrap_or(Ty::POISON));
                    // A reference whose target is already a trait value
                    // widens without a new implementation or vtable
                    // (trait.erase.keeps, trait.dyn.widen).
                    if trait_value_widens(pool, env, from, ty) {
                        continue;
                    }
                    let to = ty;
                    let TyData::TraitValue {
                        def: trait_,
                        args: trait_args,
                        ..
                    } = pool.get(to)
                    else {
                        return err("a trait-value coercion to a non-trait type");
                    };
                    // A `dyn Any` is laid out as a `dyn Inspectable`, so its
                    // vtable is `Inspectable`'s canonical dynamic key.
                    let sealed = env.decls().sealed();
                    let (trait_, trait_args) =
                        if trait_ == sealed.any && sealed.inspectable != DefId::NONE {
                            (sealed.inspectable, TyList::EMPTY)
                        } else {
                            (trait_, trait_args)
                        };
                    let vt = self.vtable(trait_, trait_args, from, id)?;
                    calls.insert(ix, Target::VTable(vt));
                }
                Action::Type | Action::CallValue | Action::Dead => {}
            }
        }
        if let Some(plan) = &plan {
            direct_calls(body, plan, sub, &known, &mut calls);
        }
        // The dispatcher's arm k calls the code instance of lifted literal
        // k directly (`fn.crossing.lift`), as a known closure.
        let arms = if self.crossing.is_some_and(|c| c.1 == item) {
            Some(&self.crossing_arms)
        } else if self.steps.is_some_and(|s| s.0 == item) {
            Some(&self.step_arms)
        } else {
            None
        };
        if let Some(arms) = arms {
            let values = (0..body.len()).filter(|&i| body.tags[i] == Tag::CallValue);
            for (i, &key) in values.zip(arms) {
                calls.insert(hd_tir::ir::u32_of(i), Target::KnownClosure(key));
                reps.hash(key);
            }
        }
        if sub == Sub::Body(0) {
            self.hash_signature(item, args, &mut reps);
        }
        sub.hash_into(&mut reps);
        if self.out.calls.len() <= id.idx() {
            self.out.calls.resize_with(id.idx() + 1, HashMap::default);
            self.out.callee_reps.resize(id.idx() + 1, Hash128(0));
        }
        self.out.calls[id.idx()] = calls;
        self.out.callee_reps[id.idx()] = reps.finish();
        if effects.guarded {
            if self.out.threads {
                self.work.push(id);
            } else {
                self.unthreaded.push(id);
            }
        }
        Ok(())
    }
}

/// Collection rule 1 of `crates/hd_opt/DESIGN.md` (optimization pipelines) §2.2, direct calls: each
/// `CallValue` the plan gives a callee source records
/// `Target::KnownClosure` when that source is a known closure in the
/// instance being scanned. A `Made` source is one when its instruction's
/// target is a closure's code instance. A `Param` source is one, in the
/// instance's own sub-body `sub`, when `known` holds that parameter.
fn direct_calls(
    body: &Body,
    plan: &BodyPlan,
    sub: Sub,
    known: &[(u32, Hash128)],
    calls: &mut HashMap<u32, Target>,
) {
    let subs = plan
        .direct
        .iter()
        .any(|d| matches!(d.1, Source::Param(_)))
        .then(|| body.inst_subs());
    // The planner names CallValue instructions in this exact body; the scan
    // above records other tags, so none has a target before this loop.
    for &(ix, source) in &plan.direct {
        let i = ix as usize;
        let key = match source {
            Source::Made(m) => match calls.get(&m) {
                Some(&Target::Closure(key)) => key,
                _ => continue,
            },
            Source::Param(p) => {
                let own = subs
                    .as_ref()
                    .is_some_and(|s| matches!(sub, Sub::Body(k) if u32::from(k) == s[i]));
                match known.iter().find(|k| k.0 == p) {
                    Some(&(_, key)) if own => key,
                    _ => continue,
                }
            }
        };
        calls.insert(ix, Target::KnownClosure(key));
    }
}

/// The arguments collection keys a lifted generic local function's
/// instance by (`hd_tir::ir::lift`): its sub-body at item `item`'s
/// instance arguments `args` followed by its own, `own` (from parameter
/// index `first`), by parameter index. It binds the item's parameters and
/// those of the functions it stands in, `around`
/// (`hd_tir::ir::Lifting::scope`), which every call site sees bound; any
/// other stays itself, so the instance owns the function alone. `None`
/// for a parameter outside the item's owner's.
pub fn lifted_args<E: ProgramEnv + ?Sized>(
    pool: &InternPool,
    env: &E,
    item: DefId,
    args: TyList,
    around: &[(u32, u32)],
    (first, own, context): (u32, &[Ty], TyList),
) -> Option<TyList> {
    let owner = env.generics_owner(item);
    let skip = env.parent(owner).map_or(0, |p| p.1);
    let fixed = env.generic_rows(owner).len();
    let current = pool.list_items(args);
    let start = skip + first as usize;
    let len = around
        .iter()
        .map(|&(f, n)| skip + (f + n) as usize)
        .chain([start + own.len(), fixed])
        .max()
        .unwrap_or(0);
    // The context is sorted sparse (argument index, bound type) pairs.
    // Identity slots are omitted rather than becoming live generic types.
    let bindings = instance::argument_bindings(pool, context)?;
    let mut bindings = bindings.into_iter().peekable();
    let mut kept_slots = vec![false; len];
    kept_slots[..fixed].fill(true);
    for &(first, count) in around {
        let from = skip + first as usize;
        kept_slots[from..from + count as usize].fill(true);
    }
    let all: Option<Vec<Ty>> = (0..len)
        .map(|p| {
            let index = p.checked_sub(skip).and_then(|x| u32::try_from(x).ok());
            while bindings.peek().is_some_and(|&(index, _)| index < p) {
                bindings.next();
            }
            let bound = bindings
                .peek()
                .filter(|&&(index, _)| index == p)
                .map(|&(_, ty)| ty)
                .or_else(|| current.get(p).copied());
            if p >= start && p - start < own.len() {
                Some(own[p - start])
            } else if kept_slots[p]
                && let Some(t) = bound
            {
                Some(t)
            } else {
                let index = u16::try_from(index?).ok()?;
                Some(pool.intern_ty(&TyData::Param(ParamRef { owner, index })))
            }
        })
        .collect();
    Some(pool.list(&all?))
}

/// Whether a body may run other code: a call of any form, or a map
/// operation that hashes and compares its key through impls (§13.12). A
/// body that does not can never reach `block_on`, so its `DefaultCall`
/// needs no forbidden-context bracket (`crates/hd_mono/DESIGN.md` §12.3).
/// The bits of a default body that is one scalar constant: a root block
/// with no instruction but its parameters' exit releases, moot when no
/// call passes them, whose value is a constant other than a string
/// (`crates/hd_mono/DESIGN.md` §13.13).
fn scalar_constant(body: &Body) -> Option<u64> {
    let root = *body.sub_root.first()? as usize;
    let rec = body.record(body.data[root][0]);
    if body.tags.get(root) != Some(&Tag::Block)
        || rec.iter().any(|&s| body.tags[s as usize] != Tag::Release)
    {
        return None;
    }
    let tail = hd_tir::ir::Ref(body.data[root][1]);
    if tail.as_inst().is_some() || tail.0 == hd_tir::ir::NONE {
        return None;
    }
    let &(ty, bits) = body
        .consts
        .get((tail.0 & !hd_tir::ir::Ref::CONST_BIT) as usize)?;
    (ty != Ty::STRING).then_some(bits)
}

/// Whether a default body's result is a reference to all of one of its
/// own locals: a new object that the reference takes. A caller-side copy
/// relocates that local before ownership decides its storage and lifetime.
#[must_use]
pub fn default_returns_new_object(body: &Body) -> bool {
    let Some(&root) = body.sub_root.first() else {
        return false;
    };
    let mut v = root;
    while let Some(i) = hd_tir::ir::Ref(v).as_inst() {
        let i = i.0 as usize;
        let [a, w] = body.data[i];
        match body.tags[i] {
            Tag::Block => v = w,
            Tag::Scope => v = a,
            Tag::Coerce if body.row_adaptation(i).is_none() => v = a,
            Tag::Ref => {
                let p = body.view(a);
                return p.whole()
                    && matches!(p.root, hd_tir::ir::Root::Local(l)
                        if body.local_flags[l as usize] & hd_tir::ir::local_flags::PARAM == 0);
            }
            _ => return false,
        }
    }
    false
}

/// Whether evaluating a default needs the runtime guard against `block_on`.
#[must_use]
pub fn default_needs_bracket(body: &Body) -> bool {
    (0..body.len()).any(|i| {
        matches!(
            body.tags[i],
            Tag::Call
                | Tag::CallValue
                | Tag::DefaultCall
                | Tag::Await
                | Tag::AwaitValue
                | Tag::AwaitAll
        )
    })
}

/// `std-simd.bitcast.size`: `Simd[T, N]::bitcast::[U, M]` at type
/// arguments `[T, N, U, M]` keeps the vector's size, else
/// `simd-bitcast-size`, found here once the arguments are known.
fn bitcast_size(pool: &InternPool, args: &[Ty]) -> StageResult<()> {
    let bytes = |lane, count| match (pool.get(lane), pool.get(count)) {
        (TyData::Prim(p), TyData::Const(hd_types::ConstValue::Int { bits, .. })) => {
            let width = scalar::integer_type(p, pool.target())
                .map_or(if p == Prim::F64 { 64 } else { 32 }, |t| t.0);
            Some(u64::from(width) / 8 * bits)
        }
        _ => None,
    };
    match args {
        &[t, n, u, m] if bytes(t, n) != bytes(u, m) => Err(NotImplemented::limit(
            Stage::Collect,
            hd_base::Limit::BitcastSize,
            "a `bitcast` keeps the vector's size, but this one changes it",
        )),
        _ => Ok(()),
    }
}

fn note_data(pool: &InternPool, env: &dyn ProgramEnv, t: Ty, out: &mut BTreeSet<DefIdOrd>) {
    if let Some((def, _)) = pool.adt(t)
        && env.data_fields(def).is_some()
        && out.insert(DefIdOrd(env.path_hash(def), def.raw()))
    {
        for f in env.data_fields(def).unwrap_or_default() {
            note_data(pool, env, f, out);
        }
    }
}

/// Collection from `root` (`crates/hd_mono/DESIGN.md` §13.1) and the init bodies `inits`
/// of the groups it reaches, in initialization order: every reachable
/// instance, each call's target and the data types; or the stop
/// at an instantiation limit. With `joined_inputs` (a REPL session's
/// program, every kept input joined), each init body is also a root of the
/// host boundary, since each input's init runs with the entry's providers.
/// With `open_world` (a REPL input, which later inputs extend), every
/// table keeps every slot ([`Collected::all_slots`]). `planner` holds the
/// pipeline's body-unit passes, whose plans collection applies (`plan`).
pub fn collect(
    pool: &InternPool,
    env: &dyn ProgramEnv,
    solver: &dyn Solver,
    root: DefId,
    inits: &[DefId],
    extra: &[(DefId, TyList)],
    joined_inputs: bool,
    open_world: bool,
    planner: &dyn Planner,
) -> StageResult<Result<Collected, TooDeep>> {
    collect_roots(
        pool,
        env,
        solver,
        Some(root),
        inits,
        extra,
        joined_inputs,
        open_world,
        planner,
    )
}

/// Collects development fixture bodies at their supplied types, without an
/// executable entry or host-boundary codec discovery. `roots` may be empty;
/// their keys are returned in [`Collected::extra`]. Ordinary calls collect
/// named generic instantiations and closures as in [`collect`].
pub fn collect_fixtures(
    pool: &InternPool,
    env: &dyn ProgramEnv,
    solver: &dyn Solver,
    inits: &[DefId],
    roots: &[(DefId, TyList)],
    planner: &dyn Planner,
) -> StageResult<Result<Collected, TooDeep>> {
    collect_roots(pool, env, solver, None, inits, roots, false, false, planner)
}

fn collect_roots(
    pool: &InternPool,
    env: &dyn ProgramEnv,
    solver: &dyn Solver,
    root: Option<DefId>,
    inits: &[DefId],
    extra: &[(DefId, TyList)],
    joined_inputs: bool,
    open_world: bool,
    planner: &dyn Planner,
) -> StageResult<Result<Collected, TooDeep>> {
    let mut cx = Cx {
        signatures: HashMap::default(),
        methods: HashMap::default(),
        direct: HashMap::default(),
        unsupplied: HashSet::default(),
        effects: root.and_then(|d| env.effect_store(d)),
        pool,
        env,
        solver,
        penv: ParamEnv::default(),
        memo: BodyMemo::default(),
        selected: HashMap::default(),
        permission_sensitive: HashMap::default(),
        permission_shared: HashMap::default(),
        canons: CanonMemo::default(),
        layouts: HashMap::default(),
        reaches: HashMap::default(),
        depths: HashMap::default(),
        at: None,
        too_deep: None,
        out: Collected {
            all_slots: open_world,
            ..Collected::default()
        },
        work: Vec::new(),
        joined_inputs,
        planner,
        plans: HashMap::default(),
        spec_params: HashMap::default(),
        item_bodies: HashMap::default(),
        fact_origins: facts::Origins::default(),
        fact_sources: HashMap::default(),
        fact_contexts: HashMap::default(),
        target_ids: HashMap::default(),
        fact_proofs: HashMap::default(),
        fact_body_storage: Vec::new(),
        local_scopes: HashMap::default(),
        body_subs: HashMap::default(),
        closed_depths: HashMap::default(),
        step: layout::Step::Call,
        drop_checked: HashSet::default(),
        vtables: HashMap::default(),
        pending: HashMap::default(),
        host_pending: HashMap::default(),
        slots_seen: 0,
        late_slots: Vec::new(),
        dyn_shared: HashSet::default(),
        exclusive_slotted: Vec::new(),
        slot_users: Vec::new(),
        table_users: Vec::new(),
        crossings: Vec::new(),
        crossing_numbers: HashMap::default(),
        crossing_counts: [0; 2],
        step_pick: None,
        step_arms: Vec::new(),
        step_sends: false,
        host_intrinsics: HashSet::default(),
        steps: env.step_items(),
        crossing_run: None,
        crossing_arms: Vec::new(),
        worker_sends: false,
        crossing: env.crossing_items(),
        unthreaded: Vec::new(),
    };
    if let Err(e) = cx.run(root, inits, extra) {
        return match cx.too_deep.take() {
            Some(t) => Ok(Err(t)),
            None => Err(locate_stop(e, cx.at, |at| env.source_span(at))),
        };
    }
    cx.out.callee_reps.resize(cx.out.table.len(), Hash128(0));
    cx.fold_slot_facts();
    if let Some(store) = cx.effects {
        store.finish();
    }
    let mut out = cx.out;
    out.calls.resize_with(out.table.len(), HashMap::default);
    if work::reps_wanted() {
        for (i, reps) in out.callee_reps.iter().enumerate() {
            if out.table.sub[i] == Sub::Body(0) {
                work::note_reps(env.describe(out.table.item[i]), *reps);
            }
        }
    }
    Ok(Ok(out))
}

fn locate_stop(
    error: NotImplemented,
    site: Option<SourceAt>,
    resolve: impl FnOnce(SourceAt) -> Option<hd_base::Span>,
) -> NotImplemented {
    if error.span.is_some() {
        return error;
    }
    match site.and_then(resolve) {
        Some(span) => error.at(span),
        None => error,
    }
}

impl Cx<'_> {
    fn run(
        &mut self,
        root: Option<DefId>,
        inits: &[DefId],
        extra: &[(DefId, TyList)],
    ) -> StageResult<()> {
        if let Some(root) = root {
            self.push(root, Sub::Body(0), TyList::EMPTY, InstId::NONE)?;
        }
        for i in inits {
            let k = self.push(*i, Sub::Body(0), TyList::EMPTY, InstId::NONE)?;
            self.out.inits.push(k);
        }
        // Extra roots with type arguments: the test cases after the first
        // and the `std.rt` result functions (`docs/compiler/engines-and-test-runner.md`
        // §19.1).
        for (d, args) in extra {
            let t = self.target(*d, *args, InstId::NONE)?;
            self.out.extra.push(t.key);
        }
        if let Some(root) = root {
            let mut boundary_roots = vec![(root, TyList::EMPTY)];
            boundary_roots.extend(extra.iter().copied());
            // A session's joined REPL inputs each run their init with the
            // entry's providers, so each init body is a root of the boundary
            // too.
            if self.joined_inputs {
                boundary_roots.extend(inits.iter().map(|d| (*d, TyList::EMPTY)));
            }
            self.note_boundary_codecs(&boundary_roots)?;
        }
        // Breadth-first in push order (`crates/hd_mono/DESIGN.md` §13.4): the first
        // instance over a limit is the same on every run.
        let mut next = 0;
        self.drain(&mut next)?;
        // A program that sends to a worker holds the worker's root, which a
        // second instance runs (`std-remote.workers.serve`). Its row is an
        // entry row: its host providers' values cross the boundary.
        if self.worker_sends
            && let Some((.., serve, _)) = self.crossing
        {
            self.note_boundary_codecs(&[(serve, TyList::EMPTY)])?;
            let key = self.push(serve, Sub::Body(0), TyList::EMPTY, InstId::NONE)?;
            self.out.worker = Some((serve, key));
            self.drain(&mut next)?;
        }
        // A program that runs a step in an instance of its own holds the
        // step instance's root (`std-remote.steps.serve`), at the open row:
        // its context serves the row of every step's code.
        if self.step_sends
            && let Some((_, serve)) = self.steps
        {
            let open = self.pool.list(&[open_row(self.pool)]);
            self.note_boundary_codecs(&[(serve, open)])?;
            let key = self.push(serve, Sub::Body(0), open, InstId::NONE)?;
            self.out.step = Some((serve, key));
            self.drain(&mut next)?;
        }
        // The dispatchers (`fn.crossing.lift`): every literal is numbered
        // now, and their arms reach no new one.
        if let Some(def) = self.crossing_run.take() {
            self.dispatcher(def, TyList::EMPTY, false, &mut next)?;
        }
        if let Some((def, args)) = self.step_pick.take() {
            self.dispatcher(def, args, true, &mut next)?;
        }
        // Every dynamic call is scanned now; the copies the tables' slots
        // take add bodies but no call of another receiver.
        while self.exclusive_slots()? {
            self.drain(&mut next)?;
        }
        self.specialize_facts(&mut next)
    }

    /// Generates and scans crossing dispatcher `def`'s instance at `args`:
    /// `crossing_run`, whose arms are the lifted literals that do not
    /// suspend, which a worker runs, or `step_pick`, whose arms are those
    /// that do, which a step runs. A literal whose result is not `Wire`
    /// keeps its number with no code: no domain sends it. Cost: one arm
    /// per literal.
    fn dispatcher(
        &mut self,
        def: DefId,
        args: TyList,
        suspends: bool,
        next: &mut usize,
    ) -> StageResult<()> {
        let wire = self.crossing.map_or(DefId::NONE, |c| c.3);
        let mut arms = Vec::new();
        let mut keys = Vec::new();
        for &(number, key, f) in &self.crossings.clone() {
            let TyData::Fn {
                result,
                suspends: s,
                ..
            } = self.pool.get(f)
            else {
                continue;
            };
            if s != suspends {
                continue;
            }
            if usize::try_from(number).ok() != Some(arms.len()) {
                return err("a crossing dispatcher's numbers are not dense");
            }
            let code = self.select(wire, result, TyList::EMPTY, None).is_ok();
            arms.push(code.then_some(f));
            if code {
                keys.push(key);
            }
        }
        let n = keys.len();
        let body = if suspends {
            self.step_arms = keys;
            self.env.step_pick_body(def, &arms)?
        } else {
            self.crossing_arms = keys;
            self.env.crossing_run_body(def, &arms)?
        };
        // Keyed as `Cx::scan` finds it: at the first argument, `void` for
        // none.
        let ty = self
            .pool
            .list_items(args)
            .first()
            .copied()
            .unwrap_or(Ty::VOID);
        self.out.supplied.insert((def, ty), Arc::new(body));
        self.push(def, Sub::Body(0), args, InstId::NONE)?;
        self.drain(next)?;
        let arms = if suspends {
            &self.step_arms
        } else {
            &self.crossing_arms
        };
        if arms.len() != n {
            return err("a crossing dispatcher's arm numbered another literal");
        }
        Ok(())
    }

    /// Scans the work list from `next` to its end, which scans may extend.
    fn drain(&mut self, next: &mut usize) -> StageResult<()> {
        while *next < self.work.len() {
            let id = self.work[*next];
            *next += 1;
            self.drain_instance(id)?;
            self.at = None;
        }
        Ok(())
    }

    /// Stage 8 for trait tables (#2948): a slot of a `&mut self` method
    /// runs its target's exclusive copy when that copy relies on its
    /// receiver alone ([`ProgramEnv::exclusive_body`]) and every dynamic
    /// call of the method passes a receiver its caller loans exclusively
    /// for the call (`hd_tir::own::exclusive_loans`): a trait value behind
    /// a `*mut` ([`behind_mut_pointer`]).
    /// Any other path that writes the object then fails its loan check,
    /// or the program has no such path and the loan is elided. Nothing
    /// else writes behind the receiver while the copy borrows there, as
    /// for a direct call that passes `&mut` of a local or a loaned `*mut`
    /// receiver (`hd_tir::own::exclusive_call`).
    ///
    /// A target has its exclusive copy only once its instance is scanned,
    /// and the dynamic calls are all known only then, so this runs once
    /// the work list is empty, over the tables and late slots it has not
    /// seen. A slot it gave a copy goes back to its plain target if a call
    /// found later passes another receiver. Says whether it pushed a copy.
    /// Cost: each slot is looked at once and changed at most twice.
    fn exclusive_slots(&mut self) -> StageResult<bool> {
        let before = self.work.len();
        let mut slots = std::mem::take(&mut self.late_slots);
        while self.slots_seen < self.out.vtables.len() {
            let v = self.slots_seen;
            self.slots_seen += 1;
            let node = &self.out.vtables[v];
            let methods = slot_methods(self.env, node.trait_);
            for (slot, m) in methods.into_iter().enumerate() {
                work::dyn_exclusive_slot(1);
                if node.slots.get(slot).is_some_and(Option::is_some) {
                    slots.push((VTableId(v), slot, m));
                }
            }
        }
        let shared = &self.dyn_shared;
        let (back, kept) = std::mem::take(&mut self.exclusive_slotted)
            .into_iter()
            .partition(|e| shared.contains(&e.2));
        self.exclusive_slotted = kept;
        for (v, slot, _, plain) in back {
            self.out.vtables[v.0].slots[slot] = Some(plain);
        }
        let pool = self.pool;
        for (v, slot, m) in slots {
            work::dyn_exclusive_slot(1);
            let Some(t) = self.out.vtables[v.0].slots[slot].clone() else {
                continue;
            };
            let exclusive_receiver = (self.env.params(m))
                .and_then(|ps| ps.first().copied())
                .is_some_and(|p| matches!(pool.get(p), TyData::Ref { mutable: true, .. }));
            if !exclusive_receiver || self.dyn_shared.contains(&m) || !self.plain_instance(&t) {
                continue;
            }
            let Some((_, copy)) =
                (self.env.exclusive_body(t.item, t.args)).filter(|&(relies, _)| relies & !1 == 0)
            else {
                continue;
            };
            let parent = (self.out.table)
                .get(t.item, Sub::Body(0), t.args)
                .unwrap_or(InstId::NONE);
            let mark = [defaults::EXCLUSIVE];
            let key = self.push_copy(t.item, t.args, &mark, || copy, parent)?;
            self.out.vtables[v.0].slots[slot] = Some(CallTarget { key, ..t.clone() });
            self.exclusive_slotted.push((v, slot, m, t));
        }
        Ok(self.work.len() > before)
    }

    /// A call of `crossing_number[F](literal, code)` (`fn.crossing.lift`):
    /// records the lifted function `code` names under its full instance
    /// identity, for both the helper's argument and the dispatcher. The
    /// instance key includes the literal and enclosing type arguments,
    /// like rustc's monomorphized symbol identity, not just its signature.
    /// The number is the literal's place among those numbered before it
    /// that suspend as it does or not, so every instance of the build
    /// gives it the same one. Cost: a few generated instructions back to
    /// the closure and one expected O(1) lookup per literal and instance.
    fn note_crossing(
        &mut self,
        body: &Body,
        i: usize,
        f: Ty,
        calls: &HashMap<u32, Target>,
    ) -> StageResult<u64> {
        let (Some(&literal), Some(&code)) = (body.call_args(i).first(), body.call_args(i).get(1))
        else {
            return err("a malformed crossing number");
        };
        let literal = (literal & hd_tir::ir::Ref::CONST_BIT != 0)
            .then(|| {
                body.consts
                    .get((literal & !hd_tir::ir::Ref::CONST_BIT) as usize)
            })
            .flatten()
            .map(|c| c.1);
        // The closure: the argument, or the one stored into the local it
        // reads.
        let mut at = code as usize;
        if body.tags.get(at) == Some(&Tag::Read) {
            let word = body.data[at][0];
            at = (0..at)
                .rev()
                .find(|&s| body.tags[s] == Tag::Store && body.data[s][0] == word)
                .map_or(usize::MAX, |s| body.data[s][1] as usize);
        }
        let (Some(_literal), Some(&Target::Closure(key))) =
            (literal, calls.get(&hd_tir::ir::u32_of(at)))
        else {
            return err("a crossing number without its literal");
        };
        if let Some(&number) = self.crossing_numbers.get(&key) {
            return Ok(number);
        }
        let suspends = matches!(self.pool.get(f), TyData::Fn { suspends: true, .. });
        let count = &mut self.crossing_counts[usize::from(suspends)];
        let number = *count;
        *count += 1;
        self.crossing_numbers.insert(key, number);
        self.crossings.push((number, key, f));
        Ok(number)
    }
}

#[cfg(test)]
mod lending_tests {
    use super::*;

    fn target(item: u32) -> CallTarget {
        CallTarget {
            key: Hash128(u128::from(item)),
            item: DefId::from_raw(item),
            args: TyList::EMPTY,
            ret: Ty::VOID,
            kind: TargetKind::Instance,
            lends: 0,
        }
    }

    /// Every call target collection records, in each place it keeps one,
    /// and every instance get the mask decided for their item, so no
    /// reader of the call sees an undecided one (#3309).
    #[test]
    fn every_recorded_call_carries_its_decided_lending() {
        let mut c = Collected::default();
        c.table.item = vec![DefId::from_raw(1), DefId::from_raw(2)];
        c.table.args = vec![TyList::EMPTY; 2];
        c.calls = vec![HashMap::from_iter([
            (0, Target::Call(target(3))),
            (
                1,
                Target::Default {
                    call: target(4),
                    bracket: false,
                    owned: false,
                },
            ),
            (
                2,
                Target::CrossingNumber {
                    call: target(5),
                    number: 0,
                },
            ),
            (3, Target::Dyn),
        ])];
        c.vtables = vec![VTable {
            trait_: DefId::from_raw(0),
            slots: vec![Some(target(6)), None],
            recv: vec![SlotRecv::Payload; 2],
            parents: Vec::new(),
            digest: Hash128(0),
        }];
        c.host_defaults
            .insert((DefId::from_raw(0), Ty::VOID), target(7));
        c.boundary.insert(
            Ty::VOID,
            BoundaryCodecs {
                package_encode: None,
                package_decode: None,
                encode: None,
                decode: None,
                handle_ref: None,
                seq: Some(SeqCodec {
                    elem: Ty::VOID,
                    span: Some([target(8), target(9)]),
                    build: Some([target(10), target(11), target(12), target(13)]),
                }),
                table: Some(TableCodec {
                    key: Ty::VOID,
                    value: Ty::VOID,
                    walk: Some((Ty::VOID, Ty::VOID, [target(14), target(15), target(16)])),
                    build: Some([target(17), target(18)]),
                }),
            },
        );
        // Each item's instance receives the parameter its number names.
        c.decide_lending(&|item, _| 1 << item.raw());
        assert_eq!(c.table.lent, vec![1 << 1, 1 << 2]);
        let mut seen = Vec::new();
        c.each_target(&mut |ct| seen.push((ct.item.raw(), ct.lends)));
        hd_base::SliceSort::sort_stable(&mut seen[..]);
        let want: Vec<(u32, u64)> = (3..=18).map(|k| (k, 1 << k)).collect();
        assert_eq!(seen, want);
    }
}

#[cfg(test)]
mod selection_diagnostics_tests {
    use super::*;
    use hd_base::{FileId, Span};

    #[test]
    fn collection_stops_use_the_call_site_and_preserve_inner_spans() {
        let source = Span {
            file: FileId::from_raw(2),
            lo: 10,
            hi: 20,
        };
        let inner = Span {
            file: FileId::from_raw(3),
            lo: 30,
            hi: 40,
        };
        let site = SourceAt {
            item: DefId::from_raw(7),
            derived: true,
            node: NodeIdx::from_raw(9),
        };
        let error = || NotImplemented::bug(Stage::Collect, "checked trait selection failed");
        let located = locate_stop(error(), Some(site), |at| {
            assert_eq!(at, site);
            Some(source)
        });
        assert_eq!(located.span, Some(source));
        assert!(located.bug);
        let preserved = locate_stop(error().at(inner), Some(site), |_| {
            std::panic!("an inner span needs no lookup")
        });
        assert_eq!(preserved.span, Some(inner));
        assert_eq!(locate_stop(error(), Some(site), |_| None).span, None);
        assert_eq!(
            locate_stop(error(), None, |_| {
                std::panic!("a generated body has no call-site lookup")
            })
            .span,
            None
        );
    }
}
