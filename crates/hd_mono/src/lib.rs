#![forbid(unsafe_code)]
//! `hd_mono`: what a collected program is (`Collected`: the
//! `InstanceTable`, each call's target, the vtables), read from the
//! optimizer's stage (`told`), which collects it
//! (`selfhost/src/mono/collect.hd`, `crates/hd_mono/DESIGN.md` §13.1 to
//! §13.3); instance keys and A1 classes from `layout`; and trait selection
//! through the solver's `select` plus a head match. Reads TIR and
//! interfaces only, never syntax.

use hd_types::AdtId;
pub mod layout;
pub mod marks;
pub mod rows;
pub mod told;
pub mod work;

use hd_base::SliceSort as _;
use hd_base::{HashMap, HashSet};
use hd_types::ANON_SUM;
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::sync::Arc;

use hd_base::{DefId, Hash128, InstId};
use hd_tir::ir::{Body, SourceAt};
use hd_types::{InternPool, Ty, TyData, TyList};

mod type_depth;

pub use type_depth::type_argument_depth;

pub use crate::layout::Sub;
use crate::layout::{CanonMemo, LayoutEnv, canon};

/// What collection reads about the program (the driver implements it over
/// TIR and interfaces).
pub trait ProgramEnv: LayoutEnv {
    fn body(&self, def: DefId) -> Option<&Body>;
    /// Whether `def` has a body ([`ProgramEnv::body`]), asked without
    /// running the passes over it.
    fn has_body(&self, def: DefId) -> bool;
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
    /// Whether the function is marked `@cold`: each direct call of it goes
    /// through the function table (`annot.inline.cold`).
    fn cold(&self, _def: DefId) -> bool;
    /// Whether the function is marked `@inline(.Never)` or `@cold`: no
    /// build copies its body into a caller (`annot.inline.never`), the
    /// link's leaf and forwarder folds included.
    fn never_inline(&self, def: DefId) -> bool;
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
    /// (`value_paths` of `selfhost/src/layout/facts.hd`); `None` when unknown.
    fn data_field_names(&self, _def: DefId) -> Option<Vec<String>>;
    /// Variant and payload field names in `LayoutEnv::enum_variants` order,
    /// for generated host interfaces. `None` when names are unavailable.
    fn enum_variant_names(&self, _def: DefId) -> Option<Vec<(String, Vec<String>)>>;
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
}

/// Why `Simd[T, N]` or `Mask[T, N]` `t` has no layout: a lane count outside
/// 1, 2, 4, ..., 64, which an instance of generic code can make
/// (`types.simd.lane-count.instance`). `None` for any other type.
pub fn lane_count_error(
    pool: &InternPool,
    env: &dyn ProgramEnv,
    t: Ty,
) -> Option<hd_base::NotImplemented> {
    let (def, args) = pool.adt(t)?;
    env.vector(def)?;
    let count = *pool.list_items(args).get(1)?;
    let TyData::Const(hd_types::ConstValue::Int { bits, .. }) = pool.get(count) else {
        return None;
    };
    (!hd_base::limits::simd_lanes(bits)).then(|| {
        hd_base::NotImplemented::limit(
            hd_base::Stage::Emit,
            hd_base::Limit::LaneCount,
            hd_base::limits::simd_lane_count_message(&shown_type(pool, env, t), bits),
        )
    })
}

/// The `type-too-large` stop for the values of `what`
/// (`types.limit.value-size.error`); rustc's `LayoutError::SizeOverflow`
/// message.
#[must_use]
pub fn too_large(what: &str) -> hd_base::NotImplemented {
    hd_base::NotImplemented::limit(
        hd_base::Stage::Emit,
        hd_base::Limit::ValueSize,
        format!(
            "values of `{what}` are too big for the target: one value may take at most {} bytes",
            hd_base::limits::VALUE_SIZE
        ),
    )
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
    /// Per method that can have a slot, its target, or `None` for one that
    /// keeps none (`Collected.keeps` of `selfhost/src/mono/program.hd`):
    /// collection never resolves it.
    pub slots: Vec<Option<CallTarget>>,
    pub parents: Vec<VTableId>,
    /// Own slot representations and ordered parent digests, computed once.
    /// Never replay a parent's hash stream once per inheritance path.
    digest: Hash128,
}

#[derive(Clone, Copy, Debug)]
pub struct HostBridge {
    pub wire: Ty,
    pub adapter: DefId,
}

/// Only profiles and package hosts use private-field codecs. Built-in
/// ABI rows lower the fields directly (`selfhost/src/tables/boundary.hd`).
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
/// trait value reference behind a new object (`selfhost/src/mono/boundary.hd`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostItems {
    pub encode: DefId,
    pub decode: DefId,
    pub package_encode: DefId,
    pub package_decode: DefId,
    pub host_provider: DefId,
    /// The trait items a sequence or a map crosses through
    /// (`selfhost/src/mono/boundary.hd`).
    pub boundary: hd_types::BoundaryItems,
}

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
    /// The bodies the compiler writes for an intrinsic at one type that the
    /// program reaches, by `(intrinsic, type)`.
    pub supplied: HashMap<(DefId, Ty), Arc<Body>>,
    /// Bodies whose constant defaults were folded before collection.
    pub instance_bodies: HashMap<InstId, Arc<Body>>,
    /// The trait methods that scanned code calls through a trait value
    /// ([`Target::Dyn`], a function reference's adapter included).
    pub dyn_methods: HashSet<DefId>,
    /// Whether every method with a slot keeps it (`Collected.keeps`):
    /// a REPL session's, whose later inputs call the tables built earlier.
    pub all_slots: bool,
    /// Per instance, the slot facts its code reads besides its own TIR
    /// (`Cx::fold_slot_facts`), also folded into its `callee_reps`: the
    /// kept slots of each trait whose table layout it may read, and the
    /// final digest of each table it builds. Zero for one that reads none.
    pub slot_facts: Vec<Hash128>,
    /// The function references' adapters whose one call gives a parameter's
    /// loan, which the adapter counts.
    pub borrowing: HashSet<InstId>,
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
    /// What the program's tables are made from (`pkg.mono.told.read_for_tables`),
    /// which only that stage reads.
    pub for_tables: Vec<u8>,
    pub whole: Whole,
    pub loans: Loans,
}

/// What the program's pointer loans are, decided once it is collected
/// (`selfhost/src/mono/loans.hd`); an instance by its row.
#[derive(Debug, Default)]
pub struct Loans {
    /// The loans elision keeps: the instruction that takes one, and the
    /// step of its place it lies at.
    pub kept: HashMap<InstId, Vec<(u32, u32)>>,
    /// Whether a kept loan can cross a return.
    pub returned: bool,
    /// The types whose objects a loan may hold, true where one may be
    /// exclusive. Empty, no access checks a borrow state.
    pub types: HashMap<Ty, bool>,
    /// What each instance's accesses reach of them.
    pub reached: Vec<Vec<Reached>>,
    /// The top-level bindings that a place writes, which an init's store of
    /// a whole one does not (`ref.excl.alias.global`).
    pub written: HashSet<DefId>,
    /// The bindings that each instance gives an address to, in its
    /// instruction order.
    pub addressed: Vec<Vec<(DefId, Ty)>>,
}

/// A type whose objects a loan may hold; or, `dynamic`, a trait value whose
/// receiver call lends one of the objects the program converts to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reached {
    pub ty: Ty,
    pub exclusive: bool,
    pub dynamic: bool,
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
    /// The TIR of an instance whose item is an intrinsic that the compiler
    /// writes a body for, at the instance's type. `build_id`'s, which has no
    /// type argument, is keyed at `void`.
    #[must_use]
    pub fn supplied_body(&self, pool: &InternPool, item: DefId, args: TyList) -> Option<&Body> {
        let self_ty = (pool.list_items(args).first().copied())
            .or_else(|| (args == TyList::EMPTY).then_some(Ty::VOID))?;
        self.supplied.get(&(item, self_ty)).map(AsRef::as_ref)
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
        for k in 0..t.item.len() {
            t.lent[k] |= lent(t.item[k], t.args[k]);
        }
        self.each_target(&mut |ct| ct.lends |= lent(ct.item, ct.args));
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
    }
}

pub use layout::InstanceTable;
pub use rows::{has_row_params, open_row, rowless};

/// A `DefId` ordered by its stable path hash, never by run ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DefIdOrd(pub Hash128, pub u32);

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
        // (`pkg.mono.program.lifted_args`), and a stored unit names it (#2423).
        TyData::Param(p) => {
            let _ = write!(out, "T{}@{}", p.index, def_name(env, printed, p.owner));
        }
        TyData::Infer(v) => {
            let _ = write!(out, "?{}", v.raw());
        }
        TyData::Canon(_) if printed && rows::is_open_key(pool, t) => out.push_str("{open row}"),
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
        c.table.lent = vec![0; 2];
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
            parents: Vec::new(),
            digest: Hash128(0),
        }];
        // Each item's instance receives the parameter its number names.
        c.decide_lending(&|item, _| 1 << item.raw());
        assert_eq!(c.table.lent, vec![1 << 1, 1 << 2]);
        let mut seen = Vec::new();
        c.each_target(&mut |ct| seen.push((ct.item.raw(), ct.lends)));
        hd_base::SliceSort::sort_stable(&mut seen[..]);
        let want: Vec<(u32, u64)> = (3..=6).map(|k| (k, 1 << k)).collect();
        assert_eq!(seen, want);
    }
}
