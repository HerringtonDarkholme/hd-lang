#![forbid(unsafe_code)]
//! `hd_mono`: what a collected program is (`Collected`: the
//! `InstanceTable`, each call's target, the vtables), read from the
//! optimizer's stage (`told`), which collects it
//! (`selfhost/src/mono/collect.hd`, `crates/hd_mono/DESIGN.md` §13.1 to
//! §13.3); instance keys and A1 classes from `layout`; and trait selection
//! through the solver's `select` plus a head match. Reads TIR and
//! interfaces only, never syntax.

use hd_types::AdtId;
pub mod dyn_graph;
pub mod instance;
pub mod lanes;
pub mod layout;
pub mod marks;
pub use hd_tir::opaque;
pub mod rows;
pub mod scalar;
pub mod told;
pub mod work;

use hd_base::SliceSort as _;
use hd_base::{HashMap, HashSet};
use hd_types::ANON_SUM;
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::sync::Arc;

use hd_base::{DefId, Hash128, InstId};
use hd_tir::ir::{Body, Callee, ChoiceKind, SourceAt};
use hd_types::solver::{
    BodyMemo, ConcreteTraitRef, Declarations, GlobalMemo, ImplUniverseId, Impls, ParamEnv,
    Selection, SolveCx, Solver, TraitRef,
};
use hd_types::{InternPool, ParamRef, Ty, TyData, TyList};

mod type_depth;

pub use instance::{instantiate, settled};
pub use type_depth::type_argument_depth;

pub use crate::layout::Sub;
use crate::layout::{CanonMemo, LayoutEnv, canon};

/// What collection reads about the program (the driver implements it over
/// TIR and interfaces).
pub trait ProgramEnv: LayoutEnv {
    /// The run's tables, by which a recording names its ids
    /// (`hd_tir::replay`); `None` records nothing.
    fn names(&self) -> Option<hd_tir::replay::Names<'_>> {
        None
    }

    fn body(&self, def: DefId) -> Option<&Body>;
    /// Whether `def` has a body ([`ProgramEnv::body`]), asked without
    /// running the passes over it.
    fn has_body(&self, def: DefId) -> bool;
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
    /// The method of `impl_` that implements the trait method `method`.
    fn impl_method(&self, impl_: DefId, method: DefId) -> Option<DefId>;
    /// A trait's own methods, in declaration order (the vtable shape),
    /// without compiler-intrinsic members and the associated functions,
    /// which a trait value cannot dispatch (trait.dyn.member.assoc-function).
    fn trait_methods(&self, trait_: DefId) -> Vec<DefId>;
    /// A trait's own parameter count, `Self` excluded.
    fn trait_arity(&self, trait_: DefId) -> usize;
    /// The compiler's lowering key of a body-less std function
    /// (`@intrinsic("key")`, or a compiler-supplied item by name).
    fn intrinsic(&self, def: DefId) -> Option<String>;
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

    /// The sequences the parameters of C-bound method `def` lend through
    /// `AsSpan`, by parameter index with their element types, as the
    /// checker resolved them (`module.host.package.c-references`).
    fn c_spans(&self, _def: DefId) -> Vec<(u16, Ty)> {
        Vec::new()
    }
    /// Public HD capability -> internal wire trait and ordinary generic
    /// library adapter. Rich message state never crosses a host boundary.
    fn host_bridge(&self, _key: Ty) -> Option<HostBridge>;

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
    /// The source position of a checked body's instruction, in the
    /// module that holds the body's source ([`SourceAt`]). A node of
    /// `NodeIdx::NONE` asks for the item's declaration anchor, when one
    /// is available.
    fn source_span(&self, at: SourceAt) -> Option<hd_base::Span>;
    /// The text of a string const argument (`hd_types::ConstValue::Str`).
    fn const_text(&self, p: hd_base::PathId) -> String;
    /// Where selection reads impls: owner lookup over the whole program's
    /// units (`crates/hd_check/DESIGN.md` (trait solver) §3.2, §8.3), the program being the impl
    /// universe.
    fn impls(&self) -> Impls<'_>;
    /// The program's impl universe and the run's proof memo, which
    /// selection shares with checking (`crates/hd_check/DESIGN.md` (trait solver) §7.1).
    fn solving(&self) -> (ImplUniverseId, &GlobalMemo);
    /// The declarations the solver's compiler-supplied rows read
    /// (`crates/hd_check/DESIGN.md` (trait solver) §3.9), so selection answers sealed traits as
    /// checking does.
    fn decls(&self) -> &dyn Declarations;
    /// Bit k: `item`'s instance at `args` receives its value parameter k
    /// (the receiver first) lent, as its release summary said when its
    /// component finished, which the inliner reads before collection.
    /// Only the optimized pipeline's release summaries set one
    /// (`crates/hd_opt/DESIGN.md` §9).
    fn lends(&self, _item: DefId, _args: TyList) -> u64;
    /// That pass-through's concrete layout can support a borrowed result:
    /// count-bearing Copy data with no Drop and a materialized body.
    /// This fact alone does not change a call's result convention.
    fn return_loan_parameter(&self, item: DefId, args: TyList) -> Option<u8>;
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
    pub whole: Whole,
}

/// What the link reads of a whole program, found once it is collected
/// (`selfhost/src/mono/whole.hd`).
#[derive(Debug, Default)]
pub struct Whole {
    /// The concrete types whose existing heap objects the program can write
    /// (`crates/hd_wasm/DESIGN.md` §23.28); `None` when any may be, as in a
    /// link that is not an optimized release of a closed program.
    pub written: Option<Arc<HashSet<Ty>>>,
    /// The flag methods on a call cycle (`annot.bound.recursive.flag`): each
    /// one's code answers a call made while the same instance is evaluating
    /// with `true`.
    pub cyclic: HashSet<Hash128>,
    /// The bang instances that complete at once (#2419): a bang call of one
    /// is a plain call of its body, not a suspension point.
    pub ready: HashSet<Hash128>,
    /// The trait methods whose every implementation is one.
    pub ready_slots: HashSet<DefId>,
    /// The trait methods awaited through a trait value, those a `block_on`
    /// drives there, and those with no other use there (§23.39).
    pub driven: HashSet<DefId>,
    pub blocking_driven: HashSet<DefId>,
    pub drive_only: HashSet<DefId>,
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

/// Collection stopped at an instantiation limit (`crates/hd_mono/DESIGN.md` §13.4):
/// `instantiation-too-deep`, at the call that would exceed it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TooDeep {
    /// The call's syntax node, in the source of the body that holds it;
    /// `None` when the request has no instruction (a root, an adapter).
    pub at: Option<SourceAt>,
    pub message: String,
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
