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
pub mod rows;
pub mod told;
pub mod work;

use hd_base::{HashMap, HashSet};
use hd_types::ANON_SUM;
use std::fmt::Write as _;
use std::sync::Arc;

use hd_base::{DefId, Hash128, InstId};
use hd_tir::ir::{Body, SourceAt};
use hd_types::{InternPool, Ty, TyData, TyList};

mod type_depth;

pub use type_depth::type_argument_depth;

use crate::layout::LayoutEnv;
pub use crate::layout::Sub;

/// What the driver's program answers here and in the backend.
pub trait ProgramEnv: LayoutEnv {
    /// Per instance argument: is a row parameter (`$R`), including owner
    /// arguments. A trait owner's implicit `Self` is not a row parameter.
    fn generic_rows(&self, def: DefId) -> Vec<bool>;
    /// Whether the function is marked `@cold`: each direct call of it goes
    /// through the function table (`annot.inline.cold`).
    fn cold(&self, def: DefId) -> bool;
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
    fn path_hash(&self, def: DefId) -> Hash128;
    /// A declaration's name in a diagnostic: a prelude name as written, any
    /// other declaration by its absolute qualified name.
    fn type_name(&self, def: DefId) -> String;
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

/// Where calls go: the callee's instance, its item, arguments and result type
/// under its own arguments (an erased result is cast back at the caller).
/// Each distinct target is one row.
#[derive(Clone, Debug)]
pub struct CallTarget {
    /// `NONE` for a target that is no instance: an intrinsic, or a body-less
    /// method of a built-in family.
    pub callee: InstId,
    pub item: DefId,
    pub args: TyList,
    pub ret: Ty,
    /// The receiver's type of a built-in family's method.
    pub self_ty: Option<Ty>,
    /// Bit k: the call passes its value argument k lent, with no count, as
    /// Swift SIL's `@guaranteed` apply operand
    /// ([`Collected::decide_lending`]).
    pub lends: u64,
}

/// What an instance's unit key and the program's reach graph read of what
/// collection recorded for its code (`selfhost/src/mono/unit_facts.hd`).
#[derive(Debug, Default)]
pub struct Unit {
    /// Its key, where each of its instructions goes, the closures its types
    /// reach, its slot facts and its loans, by content.
    pub digest: Hash128,
    /// The distinct call targets that its code names, as rows of
    /// [`Collected::targets`] in the order of its instructions.
    pub targets: Vec<u32>,
    /// The closures' code that it names.
    pub closures: Vec<InstId>,
    /// Each instruction that makes a trait value, in order, with its table.
    pub vtables: Vec<(u32, u32)>,
    /// The types whose objects a loan may hold that its accesses reach.
    pub reached: Vec<Ty>,
}

/// One concrete instantiated trait's vtable (`crates/hd_mono/DESIGN.md`
/// §13.5, §13.16), as the program's reach graph reads it: the instances its
/// slots call, and its parents' tables, which precede it.
#[derive(Debug)]
pub struct VTable {
    pub slots: Vec<InstId>,
    pub parents: Vec<u32>,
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

/// The output of `Collect` (`crates/hd_mono/DESIGN.md` §11.3), as the driver
/// reads it.
#[derive(Debug, Default)]
pub struct Collected {
    pub table: InstanceTable,
    pub targets: Vec<CallTarget>,
    /// Per instance.
    pub units: Vec<Unit>,
    pub vtables: Vec<VTable>,
    /// The init bodies' instances, in initialization order.
    pub inits: Vec<Hash128>,
    /// The extra roots' instances, in the order the caller gave them.
    pub extra: Vec<Hash128>,
    /// The bodies the compiler writes for an intrinsic at one type that the
    /// program reaches, by `(intrinsic, type)`.
    pub supplied: HashMap<(DefId, Ty), Arc<Body>>,
    /// Bodies whose constant defaults were folded before collection.
    pub instance_bodies: HashMap<InstId, Arc<Body>>,
    /// Whether every method with a slot keeps it (`Collected.keeps` of
    /// `selfhost/src/mono/program.hd`): a REPL session's, whose later inputs
    /// call the tables built earlier.
    pub all_slots: bool,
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
    /// The program as the stages read it (`pkg.mono.file`), but not what
    /// [`Collected::decide_lending`] decides later.
    pub file: Vec<u8>,
    /// What every unit's emission reads of the whole program
    /// (`selfhost/src/mono/whole.hd`, `selfhost/src/mono/loans.hd`), by
    /// content.
    pub link: Hash128,
    /// The bang instances that complete at once (#2419): a bang call of one
    /// is a plain call of its body, not a suspension point.
    pub ready: Vec<InstId>,
    /// The top-level bindings that a place writes, which an init's store of
    /// a whole one does not (`ref.excl.alias.global`).
    pub written: HashSet<DefId>,
    /// The bindings that each instance gives an address to, in its
    /// instruction order.
    pub addressed: Vec<Vec<(DefId, Ty)>>,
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
    /// what an item's instance at its arguments receives lent. Swift SIL
    /// fixes `@owned` and `@guaranteed` on each apply operand before `IRGen`
    /// the same way; emission reads only these. Cost: one query per instance
    /// and per distinct target.
    pub fn decide_lending(&mut self, lent: &dyn Fn(DefId, TyList) -> u64) {
        let t = &mut self.table;
        for k in 0..t.item.len() {
            t.lent[k] |= lent(t.item[k], t.args[k]);
        }
        for to in &mut self.targets {
            to.lends |= lent(to.item, to.args);
        }
    }
}

pub use layout::InstanceTable;
pub use rows::rowless;

/// The longest type a diagnostic prints in full, in bytes; a longer one is
/// cut there and ends in `...`. A type that nests 33 deep can have 2^33
/// leaves (`instantiation-too-deep`, `crates/hd_mono/DESIGN.md` §13.4).
pub const SHOWN_TYPE_MAX: usize = 120;

/// `t` as a diagnostic spells it, by qualified names: `T?` for `Option[T]`,
/// aliases expanded. Cut at `SHOWN_TYPE_MAX` bytes: the walk stops there, so
/// its cost is bounded too, however large the type's tree. The names a program
/// reads are `pkg.mono.naming`'s.
#[must_use]
pub fn shown_type(pool: &InternPool, env: &dyn ProgramEnv, t: Ty) -> String {
    let mut out = String::new();
    name_into(pool, env, t, &mut out);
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

/// Spells `t` into `out`, and stops once `out` is longer than
/// `SHOWN_TYPE_MAX`.
fn name_into(pool: &InternPool, env: &dyn ProgramEnv, t: Ty, out: &mut String) {
    if out.len() > SHOWN_TYPE_MAX {
        return;
    }
    let list = |l: &[Ty], sep: &str, out: &mut String| {
        for (k, x) in l.iter().enumerate() {
            if out.len() > SHOWN_TYPE_MAX {
                return;
            }
            if k > 0 {
                out.push_str(sep);
            }
            name_into(pool, env, *x, out);
        }
    };
    match pool.get(t) {
        TyData::Opaque { bound, .. } => {
            out.push_str("impl ");
            name_into(pool, env, bound, out);
        }
        // A closure's type is named by its item and sub-body.
        TyData::Closure { item, sub, .. } => {
            out.push_str(&env.type_name(item));
            out.push_str("#closure");
            out.push_str(&sub.to_string());
        }
        TyData::Prim(p) => out.push_str(p.name()),
        TyData::Never => out.push_str("never"),
        // `Option[T]` is spelled `T?` (`types.option.sugar`).
        TyData::Adt(AdtId::Declared(def), args) if def == env.option() => {
            for &inner in pool.list_items(args) {
                name_into(pool, env, inner, out);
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
                name_into(pool, env, member, out);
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
                name_into(pool, env, t, out);
                if rest && i + 1 == elems.len() {
                    out.push_str("...");
                }
            }
            out.push(')');
        }
        TyData::Adt(AdtId::Declared(def), args) => {
            out.push_str(&env.type_name(def));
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
            out.push_str(&env.type_name(def));
            let args = pool.list_items(args);
            if !args.is_empty() || !bindings.is_empty() {
                out.push('[');
                list(args, ", ", out);
                for (k, (a, b)) in bindings.iter().enumerate() {
                    if k > 0 || !args.is_empty() {
                        out.push_str(", ");
                    }
                    let n = env.type_name(*a);
                    out.push_str(n.rsplit('.').next().unwrap_or(&n));
                    out.push_str(" = ");
                    name_into(pool, env, *b, out);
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
            name_into(pool, env, inner, out);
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
            name_into(pool, env, result, out);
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
            name_into(pool, env, self_ty, out);
            let n = env.type_name(assoc);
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
            let _ = write!(out, "T{}@{}", p.index, env.type_name(p.owner));
        }
        TyData::Infer(v) => {
            let _ = write!(out, "?{}", v.raw());
        }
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
