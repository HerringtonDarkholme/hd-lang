//! Instance keys, A1 classes and layout facts over the full type
//! representation (`crates/hd_mono/DESIGN.md` §13.2, §13.3; `crates/hd_wasm/DESIGN.md` §15.1, §15.2;
//! `docs/compiler/data-structures.md` §3.22).

use hd_base::SliceSort as _;
use hd_base::{DefId, Hash128, InstId, StableHasher};
use hd_base::{HashMap, HashSet};
use hd_types::AdtId;

use hd_types::{InternPool, Prim, Ty, TyData, TyList};

mod enum_boxing;
pub use enum_boxing::EnumBoxingCache;

/// The A1 class of a move-only type argument (§13.2): one non-null
/// reference, the only class a key shares. Its `Debug` text is hashed
/// into instance keys ([`instance_key`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum A1Class {
    Ref,
}

/// The std types the backend gives a built-in shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StdKind {
    Suspend,
    Other,
}

/// Follows nominal newtypes to their bases, substituting arguments: a
/// newtype erases to its base at run time (`types.newtype.construct-ref`,
/// `types.newtype.construct-value`), so value layouts see the base. Type
/// identity stays nominal; only layouts strip. The checker rejects a
/// newtype that contains itself (`types.newtype.no-recursion`), so each
/// step strips one declaration of a finite chain or one layer of the
/// type's own arguments, and the walk ends: O(the newtypes stripped).
#[must_use]
pub fn strip_newtype(pool: &InternPool, env: &dyn LayoutEnv, t: Ty) -> Ty {
    // A closure's own type is the tuple of its code and its captures
    // (`LayoutEnv::closure_repr`), or its signature's function value.
    if let TyData::Closure { sig, .. } = pool.get(t) {
        return env.closure_repr(t).unwrap_or(sig);
    }
    let Some((mut def, mut args)) = pool.adt(t) else {
        return t;
    };
    let Some(mut base) = env.newtype_base(def) else {
        return t;
    };
    loop {
        let substitutions = pool.list_items(args);
        let t = pool.subst_owner(base, def, substitutions);
        let Some((next_def, next_args)) = pool.adt(t) else {
            return t;
        };
        let Some(next_base) = env.newtype_base(next_def) else {
            return t;
        };
        def = next_def;
        args = next_args;
        base = next_base;
    }
}

/// Declared or anonymous enum payloads (`types.union.representation`).
#[must_use]
pub fn enum_variants(
    pool: &InternPool,
    env: &dyn LayoutEnv,
    id: AdtId,
    args: TyList,
) -> Option<Vec<Vec<Ty>>> {
    match id {
        AdtId::Sum => Some(pool.list_items(args).iter().map(|&t| vec![t]).collect()),
        AdtId::Declared(def) => env.enum_variants(def, args),
        AdtId::Product { .. } => None,
    }
}

/// Product fields, substituted for a declaration and already concrete for
/// an anonymous product. Sums have variants rather than product fields.
#[must_use]
pub fn product_fields(
    pool: &InternPool,
    env: &dyn crate::ProgramEnv,
    id: AdtId,
    args: TyList,
) -> Vec<Ty> {
    match id {
        AdtId::Product { .. } => pool.list_items(args).to_vec(),
        AdtId::Declared(def) => env
            .data_fields(def)
            .unwrap_or_default()
            .into_iter()
            .map(|f| crate::subst(pool, env, def, args, f))
            .collect(),
        AdtId::Sum => Vec::new(),
    }
}

/// What layouts need to know about declared types (enum shapes).
/// A `std.simd` vector type (`types.simd.known`): a fieldless std struct
/// whose memory form the layout gives, and otherwise a plain value with
/// no counted part, so every other walk takes it as the struct it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vector {
    /// `Simd[T, N]`: `N` lanes of `T`.
    Simd,
    /// `Mask[T, N]`: stored as `N` lanes of the signed integer of `T`'s
    /// width, each 0 or all ones.
    Mask,
}

pub trait LayoutEnv {
    /// Variant payload types of an enum, or `None` for a data type.
    fn enum_variants(&self, def: DefId, args: TyList) -> Option<Vec<Vec<Ty>>>;
    /// An enum's variant payload types as declared, over its own
    /// parameters; `None` for any other item.
    fn enum_declared(&self, def: DefId) -> Option<Vec<Vec<Ty>>>;
    /// Whether `def` is an enum: [`Self::enum_declared`] without building
    /// its variants, which a type test asks once per use.
    fn is_enum(&self, def: DefId) -> bool {
        self.enum_declared(def).is_some()
    }
    /// How an enum's declaration lays out its instances
    /// ([`EnumBoxingCache::classify`]).
    fn enum_boxing(&self, def: DefId) -> EnumBoxing;
    /// Whether the instance `def[args]` of an enum is boxed: by its
    /// declaration ([`Self::enum_boxing`]), or, for one that holds a
    /// projection, by its own resolved payloads ([`recursive_instance`]).
    fn recursive_enum(&self, def: DefId, args: TyList) -> bool;
    /// Which built-in std type `def` is, if any. Required: a default of
    /// `Other` would lay out `List`, `Map` and `Suspend` as plain data.
    fn std_kind(&self, def: DefId) -> StdKind;
    /// Whether `def` is `std.rt.memory.Buffer`: an ordinary struct of an
    /// address and a capacity, whose room holds values of its type
    /// argument (`module.rt.buffer.type`), so a type that holds one holds
    /// those values too.
    fn raw_buffer(&self, def: DefId) -> bool;
    /// Which `std.simd` vector type `def` is, if any.
    fn vector(&self, def: DefId) -> Option<Vector> {
        let _ = def;
        None
    }
    /// Whether `def` implements `std.rt.Drop`, so that releasing one of
    /// its values has work even when it holds no counted reference
    /// (`module.rt.drop.glue`).
    fn has_drop(&self, def: DefId) -> bool;
    /// The base type a nominal newtype erases to at run time, over its
    /// own parameters (`types.newtype.construct-ref`,
    /// `types.newtype.construct-value`); `None` for any other item.
    fn newtype_base(&self, def: DefId) -> Option<Ty>;
    /// The prelude enum `Option`, which `T?` names (`types.option.sugar`).
    fn option(&self) -> DefId;
    /// The value a closure's own type `t` (`fn.closure.own-type`) is at run
    /// time: the tuple of its code's table slot and its captures, a
    /// shared one as its cell's `*mut T`, laid out as the closure's code
    /// reads its environment. `None` keeps the signature's function value,
    /// for an environment that has no bodies.
    fn closure_repr(&self, t: Ty) -> Option<Ty> {
        let _ = t;
        None
    }
}

/// How an enum's declaration lays out its instances.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnumBoxing {
    /// Every instance is a value: the declaration is in no cycle and
    /// holds no projection by value.
    Value,
    /// Every instance is boxed: the declaration is self-recursive
    /// ([`EnumBoxingCache`]).
    Boxed,
    /// The declaration holds a projection by value and is in no cycle:
    /// each instance decides from its resolved payloads
    /// ([`recursive_instance`]), as rustc lays out each monomorphic
    /// instance rather than the generic declaration.
    ByInstance,
}

/// Whether the instance `def[args]` of an [`EnumBoxing::ByInstance`] enum
/// is boxed: whether its payloads, at `args` with every projection
/// resolved ([`LayoutEnv::enum_variants`]), hold `def` again, at any
/// arguments, through the value positions of [`EnumBoxingCache`] and a
/// union's members. A [`EnumBoxing::Boxed`] enum is an address and ends a
/// path.
///
/// Only a projection hides an edge from the declarations, so every cycle
/// they miss passes through a `ByInstance` instance, whose own walk finds
/// it. A `ByInstance` enum met again on the current path is a cycle of
/// its own or a chain that may grow through projections (`Item` of `W[T]`
/// bound to `E[W[W[T]]]`): `def[args]` is boxed then, as a declared cycle
/// boxes every enum on it, which keeps the walk and the layout finite.
///
/// Cost: an explicit depth-first stack over distinct instances, each
/// expanded once, so linear in the payload types of the enum instances
/// `def[args]` holds by value; the caller memoizes per instance.
#[must_use]
pub fn recursive_instance(
    pool: &InternPool,
    env: &dyn LayoutEnv,
    def: DefId,
    args: TyList,
) -> bool {
    let payloads = |d: DefId, a: TyList| env.enum_variants(d, a).unwrap_or_default().concat();
    // One frame per expanded instance on the current path: its enum and
    // the value-held types left to visit.
    let mut path: Vec<(DefId, Vec<Ty>)> = vec![(def, payloads(def, args))];
    let mut seen: HashSet<Ty> = HashSet::default();
    while let Some((_, todo)) = path.last_mut() {
        let Some(t) = todo.pop() else {
            path.pop();
            continue;
        };
        let t = strip_newtype(pool, env, t);
        match pool.get(t) {
            TyData::Adt(AdtId::Sum | AdtId::Product { .. }, args) => {
                todo.extend_from_slice(pool.list_items(args));
            }
            TyData::Adt(AdtId::Declared(d), a) => {
                // This enum-instance walk stops at non-enum ADTs.
                if !env.is_enum(d) {
                    continue;
                }
                if d == def {
                    return true;
                }
                match env.enum_boxing(d) {
                    EnumBoxing::Boxed => continue,
                    EnumBoxing::ByInstance if path.iter().any(|(on, _)| *on == d) => return true,
                    EnumBoxing::ByInstance | EnumBoxing::Value => {}
                }
                if seen.insert(t) {
                    path.push((d, payloads(d, a)));
                }
            }
            // A scalar, a function, a trait value or a reference is one
            // leaf or address. Resolved payloads hold no parameter,
            // projection, opaque result or inference variable.
            TyData::Prim(_)
            | TyData::Never
            | TyData::Poison
            | TyData::Const(_)
            | TyData::Fn { .. }
            | TyData::Closure { .. }
            | TyData::TraitValue { .. }
            | TyData::Ref { .. }
            | TyData::Opaque { .. }
            | TyData::Param(_)
            | TyData::Assoc { .. }
            | TyData::Infer(_)
            | TyData::Canon(_)
            | TyData::Row(_)
            | TyData::Context(_) => {}
        }
    }
    false
}

/// Strongly connected components of a graph given by successor lists:
/// per node, its component's number ([`hd_base::scc`]).
#[must_use]
pub fn sccs(succ: &[Vec<usize>]) -> Vec<usize> {
    let sccs = hd_base::scc::sccs_of(succ);
    sccs.comp.into_iter().map(|c| c as usize).collect()
}

/// Each type's `canon` digest, for one build: a type is encoded once, and
/// every type that holds it reads its digest back.
#[derive(Default, Debug)]
pub struct CanonMemo(HashMap<Ty, Hash128>);

/// `canon(T)`: the structural encoding over stable paths (§13.3), as a
/// Merkle digest. Each part of a compound type enters as its own digest,
/// memoized in `memo`, so equal types hash equal however they were built,
/// and the walk is linear in the distinct types of `t`, never in its tree
/// (a tuple that doubles per level has 2^d leaves but d + 1 types). The
/// caller supplies each item's stable path hash.
///
/// A requirement key's content hash is `canon` of the whole key, the trait
/// with its type arguments and bindings (`req.key.binding.identity`,
/// `crates/hd_mono/DESIGN.md` §13.18); content order of a row's keys is its order.
pub fn canon(
    pool: &InternPool,
    path_hash: &dyn Fn(DefId) -> Hash128,
    memo: &mut CanonMemo,
    t: Ty,
) -> Hash128 {
    if let Some(&d) = memo.0.get(&t) {
        return d;
    }
    crate::work::type_step();
    let mut h = StableHasher::new("canon");
    match pool.get(t) {
        TyData::Prim(p) => {
            h.u8(0);
            h.u8(p as u8);
        }
        TyData::Never => h.u8(1),
        TyData::Adt(AdtId::Product { rest }, args) => {
            h.u8(3);
            let items = pool.list_items(args);
            let (fixed, tail) = if rest {
                items
                    .split_last()
                    .map_or((items, None), |(&last, fixed)| (fixed, Some(last)))
            } else {
                (items, None)
            };
            canon_slice(pool, path_hash, memo, fixed, &mut h);
            if let Some(tail) = tail {
                h.hash(canon(pool, path_hash, memo, tail));
            }
        }
        TyData::Adt(def, args) => {
            h.u8(if def.get().is_some() { 2 } else { 20 });
            if let Some(def) = def.get() {
                h.hash(path_hash(def));
            }
            canon_list(pool, path_hash, memo, args, &mut h);
        }

        TyData::Fn {
            params,
            result,
            row,
            suspends,
            inputs,
            // Erased before monomorphization (`Types::erase_fn_deps`).
            deps: _,
        } => {
            h.u8(5);
            canon_list(pool, path_hash, memo, params, &mut h);
            h.hash(canon(pool, path_hash, memo, result));
            canon_row(pool, path_hash, memo, row, &mut h);
            h.u32(inputs.word(suspends));
        }
        TyData::Closure {
            item,
            sub,
            args,
            sig,
            captures,
            writes,
        } => {
            h.u8(12);
            h.hash(path_hash(item));
            h.u32(sub);
            canon_list(pool, path_hash, memo, args, &mut h);
            h.hash(canon(pool, path_hash, memo, sig));
            canon_list(pool, path_hash, memo, captures, &mut h);
            h.u8(u8::from(writes));
        }
        TyData::TraitValue {
            def,
            args,
            bindings,
        } => {
            h.u8(6);
            h.hash(path_hash(def));
            canon_list(pool, path_hash, memo, args, &mut h);
            // Bindings in content order: (associated item path, canon).
            let mut bs: Vec<(Hash128, Hash128)> = bindings
                .into_iter()
                .map(|(a, t)| (path_hash(a), canon(pool, path_hash, memo, t)))
                .collect();
            bs.sort_stable();
            h.len(bs.len());
            for (a, t) in bs {
                h.hash(a);
                h.hash(t);
            }
        }
        // Both the permission and the kind are the type's identity
        // (`ref.type.distinct`, `ref.type.kind-distinct`).
        TyData::Ref {
            inner,
            mutable,
            counted,
        } => {
            h.u8(17);
            h.u8(u8::from(mutable) | u8::from(counted) << 1);
            h.hash(canon(pool, path_hash, memo, inner));
        }
        TyData::Row(r) => {
            h.u8(8);
            canon_row(pool, path_hash, memo, r, &mut h);
        }
        TyData::Poison => h.u8(9),
        TyData::Opaque {
            owner,
            site,
            args,
            bound,
            // A function of `owner`.
            borrows: _,
        } => {
            h.u8(18);
            h.hash(path_hash(owner));
            h.u32(site);
            canon_list(pool, path_hash, memo, args, &mut h);
            h.hash(canon(pool, path_hash, memo, bound));
        }
        TyData::Param(p) => {
            h.u8(10);
            h.hash(path_hash(p.owner));
            h.u16(p.index);
        }
        TyData::Assoc {
            assoc,
            trait_,
            self_ty,
            args,
        } => {
            h.u8(11);
            h.hash(path_hash(assoc));
            h.hash(path_hash(trait_));
            h.hash(canon(pool, path_hash, memo, self_ty));
            canon_list(pool, path_hash, memo, args, &mut h);
        }
        // Inference variables and canonical placeholders never reach an
        // instance key; encode the form only, never a run-local number.
        TyData::Infer(_) => h.u8(12),
        TyData::Canon(n) => {
            h.u8(13);
            h.u32(n);
        }
        TyData::Context(r) => {
            h.u8(14);
            canon_row(pool, path_hash, memo, r, &mut h);
        }
        // A string is its text's stable path.
        TyData::Const(hd_types::ConstValue::Str(p)) => {
            h.u8(19);
            h.u8(Prim::String as u8);
            h.hash(path_hash(DefId::from_raw(p.raw())));
        }
        TyData::Const(v) => {
            h.u8(19);
            h.u8(v.prim() as u8);
            h.u64(v.bits());
        } // 15 was an owned type, `own T`, and 16 a borrowed type, `^T`;
          // they are not reused.
    }
    let d = h.finish();
    memo.0.insert(t, d);
    d
}

/// A row's keys in content order (§6.5): each key's `canon` digest, sorted.
/// The pool lists keys in this run's interning order, which must not reach
/// an instance key.
fn canon_row(
    pool: &InternPool,
    path_hash: &dyn Fn(DefId) -> Hash128,
    memo: &mut CanonMemo,
    r: hd_types::RowId,
    h: &mut StableHasher,
) {
    let mut keys: Vec<Hash128> = pool
        .row_data(r)
        .keys
        .into_iter()
        .map(|k| canon(pool, path_hash, memo, k))
        .collect();
    keys.sort_stable();
    h.len(keys.len());
    for k in keys {
        h.hash(k);
    }
    let mut params: Vec<(Hash128, u16)> = pool
        .row_data(r)
        .params
        .into_iter()
        .map(|p| (path_hash(p.owner), p.index))
        .collect();
    params.sort_stable();
    h.len(params.len());
    for (o, i) in params {
        h.hash(o);
        h.u16(i);
    }
}

fn canon_list(
    pool: &InternPool,
    path_hash: &dyn Fn(DefId) -> Hash128,
    memo: &mut CanonMemo,
    l: TyList,
    h: &mut StableHasher,
) {
    canon_slice(pool, path_hash, memo, pool.list_items(l), h);
}

fn canon_slice(
    pool: &InternPool,
    path_hash: &dyn Fn(DefId) -> Hash128,
    memo: &mut CanonMemo,
    items: &[Ty],
    h: &mut StableHasher,
) {
    h.len(items.len());
    for &t in items {
        h.hash(canon(pool, path_hash, memo, t));
    }
}

/// A type argument as the instance key sees it: canon, or its class.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyArg {
    Canon(Ty),
    Class(A1Class),
}

/// Which code of its item an instance is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Sub {
    /// A body of the item's TIR: 0 for the item's own, `k` for its
    /// closure body `k`.
    Body(u16),
    /// A function reference's adapter, which has no TIR (`crates/hd_mono/DESIGN.md`
    /// §13.11): its code forwards to one call that collection records as
    /// instruction 0.
    Adapter,
}

impl Sub {
    /// The kind, then the body index: an adapter never shares a key or a
    /// code-entry hash with a body.
    pub fn hash_into(self, h: &mut StableHasher) {
        match self {
            Sub::Body(k) => {
                h.u8(0);
                h.u16(k);
            }
            Sub::Adapter => h.u8(1),
        }
    }
}

/// `instance_key = H("inst", item path, sub, [canon(arg) or class])` (§13.3).
pub fn instance_key(
    pool: &InternPool,
    path_hash: &dyn Fn(DefId) -> Hash128,
    memo: &mut CanonMemo,
    item: DefId,
    sub: Sub,
    args: &[KeyArg],
) -> Hash128 {
    let mut h = StableHasher::new("inst");
    h.hash(path_hash(item));
    sub.hash_into(&mut h);
    h.len(args.len());
    for a in args {
        match a {
            KeyArg::Canon(t) => {
                h.u8(0);
                h.hash(canon(pool, path_hash, memo, *t));
            }
            KeyArg::Class(c) => {
                h.u8(1);
                h.str(&format!("{c:?}"));
            }
        }
    }
    h.finish()
}

/// The known closures of a specialized instance (`crates/hd_opt/DESIGN.md` (known closure calls), option
/// A2): per parameter index the instance's caller always passes one closure
/// literal for, that literal's code instance key, sorted by index. Empty
/// for every other instance.
pub type Known = Box<[(u32, Hash128)]>;

/// The table's index word for `known`: 0 when empty, so a plain instance
/// keeps its identity.
pub(crate) fn known_digest(known: &[(u32, Hash128)]) -> Hash128 {
    if known.is_empty() {
        return Hash128(0);
    }
    let mut h = StableHasher::new("known");
    h.len(known.len());
    for &(p, k) in known {
        h.u32(p);
        h.hash(k);
    }
    h.finish()
}

/// A specialized instance's key: its plain instance key, then its known
/// closures (A2's key component). Each literal is an identity, its code
/// instance key, never a hash of its body. An empty `known` is the plain
/// key itself.
#[must_use]
pub fn known_key(plain: Hash128, known: &[(u32, Hash128)]) -> Hash128 {
    if known.is_empty() {
        return plain;
    }
    let mut h = StableHasher::new("inst-known");
    h.hash(plain);
    h.hash(known_digest(known));
    h.finish()
}

/// How a request grows past the instance that makes it (§13.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Growth {
    /// The depth its chain's growth is measured from.
    pub base: u32,
    /// The nesting depth of the request's deepest type argument.
    pub arg_depth: u32,
    /// Whether this step adds one to its chain's length.
    pub counts: bool,
}

/// How an instance reaches the one it requests (§13.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// A call or another use its body makes.
    Call,
    /// Drop glue reaching a part of a type the instance already holds.
    Part,
}

impl Growth {
    /// A request that grows nothing: a root's, or one with no arguments.
    pub const FRESH: Growth = Growth {
        base: 0,
        arg_depth: 0,
        counts: false,
    };

    /// How many levels its type arguments nest past its chain's base.
    #[must_use]
    pub fn grown(&self) -> u32 {
        self.arg_depth.saturating_sub(self.base)
    }
}

/// The per-program instance table (`docs/compiler/data-structures.md` §3.22).
#[derive(Default, Debug)]
pub struct InstanceTable {
    pub item: Vec<DefId>,
    pub sub: Vec<Sub>,
    pub args: Vec<TyList>,
    /// The known closures of a specialized instance; empty for a plain one.
    pub known: Vec<Known>,
    /// Pure omitted defaults used by each instance.
    pub defaults: Vec<Box<[(u32, crate::defaults::Value)]>>,
    /// The depth its chain's growth is measured from (§13.4): its own
    /// argument depth for a request with closed arguments, else the
    /// parent's base or the parent body's deepest closed type, whichever
    /// is deeper.
    pub base: Vec<u32>,
    /// The nesting depth of the instance's deepest type argument.
    pub arg_depth: Vec<u32>,
    /// The nesting depth of the deepest type its item's body writes
    /// closed, with no type parameter: set when the instance is scanned.
    /// A request no deeper did not grow by substitution (§13.4).
    pub closed_depth: Vec<u32>,
    /// The instance that first requested it, `NONE` for a root. Collection
    /// is breadth-first, so the parents spell a shortest chain from a root.
    pub parent: Vec<InstId>,
    /// The first requesting user instruction on the instantiation path.
    /// Std and generated edges inherit it. A declaration is the fallback
    /// for a root without an instruction; never part of an instance key.
    pub origin: Vec<hd_tir::ir::SourceAt>,
    /// Consecutive generic requests ending at it, cached on insertion
    /// (§13.4). An instance with no type arguments starts a new chain;
    /// a call that shrinks its arguments, or drop glue reaching a part
    /// no deeper, inherits its parent's count.
    chain: Vec<u32>,
    #[cfg(test)]
    request_work: std::cell::Cell<usize>,
    pub key: Vec<Hash128>,
    index: hd_base::HashMap<(DefId, Sub, TyList, Hash128), InstId>,
}

// Provenance is one 12-byte value per instance, not part of its key.
const _: () = assert!(core::mem::size_of::<hd_tir::ir::SourceAt>() == 12);

/// The instantiation limits (§13.4): how far an instance's type arguments
/// grew along its chain, and the number of generic requests in a chain.
pub const MAX_DEPTH: u8 = 32;
pub const MAX_CHAIN: u32 = 256;

impl InstanceTable {
    /// The instance of `item`'s code `sub` at `args`, if collected.
    #[must_use]
    pub fn get(&self, item: DefId, sub: Sub, args: TyList) -> Option<InstId> {
        self.get_known(item, sub, args, &[])
    }

    /// The instance of `item`'s code `sub` at `args` specialized on
    /// `known` (plain when empty), if collected.
    #[must_use]
    pub fn get_known(
        &self,
        item: DefId,
        sub: Sub,
        args: TyList,
        known: &[(u32, Hash128)],
    ) -> Option<InstId> {
        self.get_with_defaults(item, sub, args, known, &[])
    }

    /// The instance at a complete specialization, including omitted defaults.
    #[must_use]
    pub fn get_with_defaults(
        &self,
        item: DefId,
        sub: Sub,
        args: TyList,
        known: &[(u32, Hash128)],
        defaults: &[(u32, crate::defaults::Value)],
    ) -> Option<InstId> {
        self.index
            .get(&(item, sub, args, crate::defaults::digest(known, defaults)))
            .copied()
    }

    /// Pushes an instance once; returns its id and whether it was new.
    /// The caller checks the limits first.
    pub fn push(
        &mut self,
        item: DefId,
        sub: Sub,
        args: TyList,
        known: &[(u32, Hash128)],
        growth: Growth,
        parent: InstId,
        key: Hash128,
    ) -> (InstId, bool) {
        self.push_with_defaults(item, sub, args, known, &[], growth, parent, key)
    }

    /// Pushes a value-specialized instance without changing plain instance keys.
    pub fn push_with_defaults(
        &mut self,
        item: DefId,
        sub: Sub,
        args: TyList,
        known: &[(u32, Hash128)],
        defaults: &[(u32, crate::defaults::Value)],
        growth: Growth,
        parent: InstId,
        key: Hash128,
    ) -> (InstId, bool) {
        if let Some(id) = self.get_with_defaults(item, sub, args, known, defaults) {
            return (id, false);
        }
        let id = InstId::from_raw(u32::try_from(self.item.len()).expect("instances"));
        let chain = self.request_chain_len(parent, growth);
        #[cfg(test)]
        self.request_work.set(self.request_work.get() + 1);
        self.item.push(item);
        self.sub.push(sub);
        self.args.push(args);
        self.known.push(known.into());
        self.defaults.push(defaults.into());
        self.base.push(growth.base);
        self.arg_depth.push(growth.arg_depth);
        self.closed_depth.push(0);
        self.parent.push(parent);
        self.origin.push(hd_tir::ir::SourceAt::decl(item));
        self.chain.push(chain);
        self.key.push(key);
        self.index.insert(
            (item, sub, args, crate::defaults::digest(known, defaults)),
            id,
        );
        (id, true)
    }

    /// The number of generic requests after a root to `id`: 0 for a root.
    #[must_use]
    pub fn chain_len(&self, id: InstId) -> u32 {
        self.chain[id.idx()]
    }

    /// The proposed request's chain length, in constant time.
    #[must_use]
    pub(crate) fn request_chain_len(&self, parent: InstId, growth: Growth) -> u32 {
        #[cfg(test)]
        self.request_work.set(self.request_work.get() + 1);
        if parent == InstId::NONE {
            0
        } else if self.args[parent.idx()] == TyList::EMPTY {
            u32::from(growth.counts)
        } else {
            self.chain_len(parent) + u32::from(growth.counts)
        }
    }

    /// How a request of `args`, `arg_depth` deep, made by `parent` through
    /// `step`, grows (§13.4), in constant time.
    ///
    /// Depth grows only past the parent's base and past every type its
    /// body writes closed. A request from a root, or from an instance
    /// with no type arguments, names only types written closed in its
    /// body, which the checker's type-size limit bounds
    /// (`types.limit.type-size`), so it starts at its own depth. This is
    /// the Swift specializer's rule: a specialization loops only when
    /// its substitutions grow past the caller's.
    ///
    /// A generic request adds one to the chain unless it shrinks: a call
    /// whose arguments nest less deep than its parent's, or drop glue
    /// reaching a part that nests no deeper, as a type's parts do.
    #[must_use]
    pub fn growth(&self, parent: InstId, args: TyList, arg_depth: u32, step: Step) -> Growth {
        let generic = args != TyList::EMPTY;
        if parent == InstId::NONE || self.args[parent.idx()] == TyList::EMPTY {
            return Growth {
                base: arg_depth,
                arg_depth,
                counts: generic,
            };
        }
        let at = parent.idx();
        let closed = self.closed_depth[at];
        let parent_depth = self.arg_depth[at];
        Growth {
            base: self.base[at].max(closed),
            arg_depth,
            counts: match step {
                Step::Call => generic && arg_depth >= parent_depth,
                Step::Part => arg_depth > parent_depth,
            },
        }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.item.len()
    }
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.item.is_empty()
    }
    /// Content order: by instance key (§6.5), never by id.
    #[must_use]
    pub fn content_order(&self) -> Vec<InstId> {
        // cost: the same table-length scan, retaining its u32 instance ids.
        let mut ids: Vec<InstId> = (0u32..).take(self.len()).map(InstId::from_raw).collect();
        ids.sort_stable_by_key(|i| self.key[i.idx()]);
        ids
    }
}

#[cfg(test)]
mod tests {
    use super::{
        A1Class, CanonMemo, Growth, InstanceTable, KeyArg, LayoutEnv, MAX_DEPTH, StdKind, Step,
        Sub, instance_key, known_key, strip_newtype,
    };
    use hd_base::SliceSort as _;
    use hd_base::{DefId, Hash128, HashMap, HashSet, InstId};
    use hd_types::{AdtId, InternPool, Ty, TyData, TyList};

    struct Env;
    impl LayoutEnv for Env {
        fn raw_buffer(&self, _def: DefId) -> bool {
            false
        }
        fn has_drop(&self, _def: DefId) -> bool {
            false
        }
        fn enum_variants(&self, def: DefId, _: TyList) -> Option<Vec<Vec<Ty>>> {
            match def.raw() {
                1 => Some(vec![vec![], vec![]]),
                2 => Some(vec![vec![Ty::I32], vec![Ty::STRING]]),
                _ => None,
            }
        }
        fn enum_declared(&self, def: DefId) -> Option<Vec<Vec<Ty>>> {
            self.enum_variants(def, TyList::EMPTY)
        }
        fn enum_boxing(&self, _: DefId) -> super::EnumBoxing {
            super::EnumBoxing::Value
        }
        fn recursive_enum(&self, _: DefId, _: TyList) -> bool {
            false
        }
        fn std_kind(&self, _: DefId) -> StdKind {
            StdKind::Other
        }
        fn newtype_base(&self, _: DefId) -> Option<Ty> {
            None
        }
        fn option(&self) -> DefId {
            DefId::from_raw(7)
        }
    }

    struct Newtypes(Vec<(DefId, Ty)>);
    impl LayoutEnv for Newtypes {
        fn raw_buffer(&self, _def: DefId) -> bool {
            false
        }
        fn has_drop(&self, _def: DefId) -> bool {
            false
        }
        fn enum_variants(&self, _: DefId, _: TyList) -> Option<Vec<Vec<Ty>>> {
            None
        }
        fn enum_declared(&self, _: DefId) -> Option<Vec<Vec<Ty>>> {
            None
        }
        fn enum_boxing(&self, _: DefId) -> super::EnumBoxing {
            super::EnumBoxing::Value
        }
        fn recursive_enum(&self, _: DefId, _: TyList) -> bool {
            false
        }
        fn std_kind(&self, _: DefId) -> StdKind {
            StdKind::Other
        }
        fn newtype_base(&self, def: DefId) -> Option<Ty> {
            self.0.iter().find(|(d, _)| *d == def).map(|(_, t)| *t)
        }
        fn option(&self) -> DefId {
            DefId::from_raw(7)
        }
    }

    #[test]
    fn a_closure_without_bodies_keeps_its_function_signature_layout() {
        let pool = InternPool::new();
        let signature = pool.intern_ty(&TyData::Fn {
            params: pool.list(&[Ty::I32]),
            result: Ty::BOOL,
            row: hd_types::RowId::EMPTY,
            suspends: false,
            inputs: hd_types::Inputs::Fixed,
            deps: hd_types::FnDeps::NONE,
        });
        for writes in [false, true] {
            let closure = pool.intern_ty(&TyData::Closure {
                item: DefId::from_raw(1),
                sub: 1,
                args: pool.list(&[Ty::STRING]),
                sig: signature,
                captures: pool.list(&[Ty::STRING]),
                writes,
            });
            assert_eq!(strip_newtype(&pool, &Env, closure), signature);
        }
    }

    #[test]
    fn strip_newtype_preserves_non_newtypes() {
        let p = InternPool::new();
        let ordinary = p.intern_ty(&TyData::Adt(
            AdtId::Declared(DefId::from_raw(1)),
            TyList::EMPTY,
        ));
        for t in [Ty::I32, Ty::STRING, ordinary] {
            assert_eq!(strip_newtype(&p, &Env, t), t);
        }
    }

    #[test]
    fn strip_newtype_fully_strips_repeated_generic_wrappers() {
        let p = InternPool::new();
        let def = DefId::from_raw(1);
        let base = p.intern_ty(&TyData::Param(hd_types::ParamRef {
            owner: def,
            index: 0,
        }));
        let env = Newtypes(vec![(def, base)]);
        for scalar in [Ty::I32, Ty::STRING] {
            let mut wrapped = scalar;
            for _ in 0..32 {
                wrapped = p.intern_ty(&TyData::Adt(AdtId::Declared(def), p.list(&[wrapped])));
            }
            assert_eq!(strip_newtype(&p, &env, wrapped), scalar);
        }
    }

    // Retired contextual walker: independent oracle for the shared type graph.
    /// The self-recursive enums among `enums`, the program's enum declarations
    /// (`crates/hd_wasm/DESIGN.md` §15.2): those whose declaration reaches itself through
    /// value positions. Value positions are enum payloads, tuple elements and
    /// `T?`, and another enum's argument when that enum holds the parameter
    /// in a value position. Data, collections, functions and trait values are
    /// references and end a path. A cycle decides, so a payload naming its
    /// own enum at growing arguments (`E[T?]` in `E[T]`) is boxed like a
    /// plain one, and every other enum's value layout is finite. A projection
    /// in a value position (`S::Item`) names no declaration here: an enum
    /// that holds one and is in no cycle is decided per instance
    /// ([`recursive_instance`]).
    #[must_use]
    fn recursive_enums(pool: &InternPool, env: &dyn LayoutEnv, enums: &[DefId]) -> HashSet<DefId> {
        value_graph(pool, env, enums).0
    }

    /// The self-recursive enums among `enums`, and those that hold a
    /// projection in a value position.
    fn value_graph(
        pool: &InternPool,
        env: &dyn LayoutEnv,
        enums: &[DefId],
    ) -> (HashSet<DefId>, HashSet<DefId>) {
        let mut g = ValueGraph {
            enums: enums.iter().copied().collect(),
            ..ValueGraph::default()
        };
        for &e in enums {
            for v in env.enum_declared(e).unwrap_or_default() {
                for f in v {
                    g.walk(pool, e, f);
                }
            }
        }
        let index: HashMap<DefId, usize> = enums.iter().enumerate().map(|(i, d)| (*d, i)).collect();
        let succ: Vec<Vec<usize>> = enums
            .iter()
            .map(|e| {
                g.edges
                    .get(e)
                    .map_or_default(|to| to.iter().filter_map(|d| index.get(d).copied()).collect())
            })
            .collect();
        let comp = super::sccs(&succ);
        let mut size: HashMap<usize, usize> = HashMap::default();
        for c in &comp {
            *size.entry(*c).or_default() += 1;
        }
        let mut out = HashSet::default();
        for (i, e) in enums.iter().enumerate() {
            if size[&comp[i]] > 1 || succ[i].contains(&i) {
                out.insert(*e);
            }
        }
        (out, g.opaque)
    }

    /// The enum graph of `recursive_enums`.
    #[derive(Default)]
    struct ValueGraph {
        enums: HashSet<DefId>,
        /// Enum to the enums it holds in a value position.
        edges: HashMap<DefId, Vec<DefId>>,
        /// An enum's parameters it holds in a value position.
        uses: HashSet<(DefId, u16)>,
        /// Arguments of an enum's parameter not known to be held yet: the
        /// declaration that wrote each, and the argument.
        waiting: HashMap<(DefId, u16), Vec<(DefId, Ty)>>,
        /// Enums with a projection in a value position.
        opaque: HashSet<DefId>,
    }

    impl ValueGraph {
        /// Walks `t`, a type `from` holds by value.
        fn walk(&mut self, pool: &InternPool, from: DefId, t: Ty) {
            let mut todo = vec![(from, t)];
            while let Some((f, t)) = todo.pop() {
                match pool.get(t) {
                    TyData::Param(p) if p.owner == f => {
                        if self.uses.insert((f, p.index)) {
                            todo.extend(self.waiting.remove(&(f, p.index)).unwrap_or_default());
                        }
                    }
                    TyData::Adt(AdtId::Declared(def), args) if self.enums.contains(&def) => {
                        self.edges.entry(f).or_default().push(def);
                        for (j, &a) in pool.list_items(args).iter().enumerate() {
                            let j = u16::try_from(j).expect("parameters");
                            if self.uses.contains(&(def, j)) {
                                todo.push((f, a));
                            } else {
                                self.waiting.entry((def, j)).or_default().push((f, a));
                            }
                        }
                    }

                    TyData::Adt(AdtId::Product { .. }, args) => {
                        todo.extend(pool.list_items(args).iter().map(|&t| (f, t)));
                    }
                    TyData::Assoc { .. } => {
                        self.opaque.insert(f);
                    }
                    _ => {}
                }
            }
        }
    }

    /// Declared enums for `recursive_enums`, by raw id.
    struct Decls {
        values: HashMap<u32, Vec<Vec<Ty>>>,
        reads: std::cell::Cell<usize>,
    }
    impl Decls {
        fn new(values: impl IntoIterator<Item = (u32, Vec<Vec<Ty>>)>) -> Self {
            Self {
                values: values.into_iter().collect(),
                reads: std::cell::Cell::new(0),
            }
        }
    }
    impl LayoutEnv for Decls {
        fn raw_buffer(&self, _def: DefId) -> bool {
            false
        }
        fn has_drop(&self, _def: DefId) -> bool {
            false
        }
        fn enum_variants(&self, def: DefId, _: TyList) -> Option<Vec<Vec<Ty>>> {
            self.enum_declared(def)
        }
        fn enum_declared(&self, def: DefId) -> Option<Vec<Vec<Ty>>> {
            self.reads.set(self.reads.get() + 1);
            self.values.get(&def.raw()).cloned()
        }
        fn enum_boxing(&self, _: DefId) -> super::EnumBoxing {
            super::EnumBoxing::Value
        }
        fn recursive_enum(&self, _: DefId, _: TyList) -> bool {
            false
        }
        fn std_kind(&self, _: DefId) -> StdKind {
            StdKind::Other
        }
        fn newtype_base(&self, _: DefId) -> Option<Ty> {
            None
        }
        fn option(&self) -> DefId {
            DefId::from_raw(7)
        }
    }

    #[test]
    fn recursive_enums_follow_value_positions_only() {
        let p = InternPool::new();
        let d = DefId::from_raw;
        let param = |owner: u32, index: u16| {
            p.intern_ty(&TyData::Param(hd_types::ParamRef {
                owner: d(owner),
                index,
            }))
        };
        let adt = |def: u32, args: &[Ty]| {
            p.intern_ty(&TyData::Adt(AdtId::Declared(d(def)), p.list(args)))
        };
        let opt = |t: Ty| adt(7, &[t]);
        // 1: `Tree[T] = Leaf(T) | Node(Tree[T], Tree[T])`.
        let tree = adt(1, &[param(1, 0)]);
        // 2: `Grow[T] = More(Grow[T?]) | Done(T)`: growing arguments.
        let grow = adt(2, &[opt(param(2, 0))]);
        // 3: `Wrap[T] = W(T) | N`; 4: `Loop = A(Wrap[Loop])`.
        // 5: `Hold[T] = H(List[T])` (9 is a data type); 6: `Flat = F(Hold[Flat])`.
        let list_of = |t: Ty| adt(9, &[t]);
        let decls = Decls::new([
            (1, vec![vec![param(1, 0)], vec![tree, tree]]),
            (2, vec![vec![grow], vec![param(2, 0)]]),
            (3, vec![vec![param(3, 0)], vec![]]),
            (4, vec![vec![adt(3, &[adt(4, &[])])]]),
            (5, vec![vec![list_of(param(5, 0))]]),
            (6, vec![vec![adt(5, &[adt(6, &[])])]]),
        ]);
        let all: Vec<DefId> = (1..=6).map(d).collect();
        let rec = recursive_enums(&p, &decls, &all);
        let mut got: Vec<u32> = rec.iter().map(|x| x.raw()).collect();
        got.sort_stable();
        assert_eq!(got, [1, 2, 4]);
        // One enum's answer needs only the enums it can hold.
        for e in &all {
            let boxed = super::EnumBoxingCache::default().classify(&p, &decls, *e)
                == super::EnumBoxing::Boxed;
            assert_eq!(boxed, rec.contains(e));
        }
        // In ascending order, Wrap and Hold are cached before their callers.
        // A held Self argument still creates a cycle; an ignored one does not.
        for mut order in [all.clone(), all.iter().copied().rev().collect()] {
            let mut cache = super::EnumBoxingCache::default();
            order.extend(all.iter().copied());
            for e in order {
                let boxed = cache.classify(&p, &decls, e) == super::EnumBoxing::Boxed;
                assert_eq!(boxed, rec.contains(&e), "declaration {}", e.raw());
            }
        }
    }

    #[test]
    fn enum_queries_share_graph_work_at_width_1000_depth_20_and_depth_20000() {
        use super::{EnumBoxing, EnumBoxingCache};
        for (width, depth) in [(100u32, 20u32), (1000, 20), (1, 20_000)] {
            let p = InternPool::new();
            let declarations = Decls::new((0..width).flat_map(|column| {
                let p = &p;
                (1..=depth).map(move |level| {
                    let raw = column * depth + level;
                    let child = if level == 1 {
                        Ty::I32
                    } else {
                        p.intern_ty(&TyData::Adt(
                            AdtId::Declared(DefId::from_raw(raw - 1)),
                            TyList::EMPTY,
                        ))
                    };
                    (raw, vec![vec![], vec![child]])
                })
            }));
            for descending in [false, true] {
                let mut cache = EnumBoxingCache::default();
                declarations.reads.set(0);
                let ((), work) = crate::work::count_enum_steps(|| {
                    for n in 0..width * depth {
                        let raw = if descending { width * depth - n } else { n + 1 };
                        assert_eq!(
                            cache.classify(&p, &declarations, DefId::from_raw(raw)),
                            EnumBoxing::Value
                        );
                    }
                });
                assert_eq!(declarations.reads.get(), (width * depth) as usize);
                assert!(work <= 16 * u64::from(width * depth), "{work}");
                let ((), cached) = crate::work::count_enum_steps(|| {
                    for raw in 1..=width * depth {
                        assert_eq!(
                            cache.classify(&p, &declarations, DefId::from_raw(raw)),
                            EnumBoxing::Value
                        );
                    }
                });
                assert_eq!(cached, 0);
                assert_eq!(declarations.reads.get(), (width * depth) as usize);
            }
        }
    }

    #[test]
    fn unrelated_declarations_and_shared_type_dags_do_not_multiply_queries() {
        use super::{EnumBoxing, EnumBoxingCache};
        let p = InternPool::new();
        let mut ty = Ty::I32;
        for _ in 0..20 {
            ty = p.product(p.list(&[ty, ty]), None);
        }
        for size in [1000u32, 10_000] {
            let declarations = Decls::new((1..=size).map(|raw| (raw, vec![vec![ty]])));
            let mut cache = EnumBoxingCache::default();
            let ((), first) = crate::work::count_enum_steps(|| {
                assert_eq!(
                    cache.classify(&p, &declarations, DefId::from_raw(1)),
                    EnumBoxing::Value
                );
            });
            assert_eq!(declarations.reads.get(), 1);
            assert!(first <= 12 * 21 + 8, "shared depth 20: {first}");
            let ((), cached) = crate::work::count_enum_steps(|| {
                assert_eq!(
                    cache.classify(&p, &declarations, DefId::from_raw(1)),
                    EnumBoxing::Value
                );
            });
            assert_eq!(cached, 0);
            assert_eq!(declarations.reads.get(), 1);
            let ((), all) = crate::work::count_enum_steps(|| {
                for raw in 2..=size {
                    assert_eq!(
                        cache.classify(&p, &declarations, DefId::from_raw(raw)),
                        EnumBoxing::Value
                    );
                }
            });
            assert!(all <= 8 * u64::from(size), "{size} shared roots: {all}");
            assert_eq!(declarations.reads.get(), size as usize);
        }
    }

    #[test]
    fn enum_queries_reuse_projection_flags_and_distinguish_mutual_cycles() {
        use super::{EnumBoxing, EnumBoxingCache};
        let p = InternPool::new();
        let d = DefId::from_raw;
        let adt = |raw| p.intern_ty(&TyData::Adt(AdtId::Declared(d(raw)), TyList::EMPTY));
        let projection = p.intern_ty(&TyData::Assoc {
            assoc: d(100),
            trait_: d(101),
            self_ty: Ty::I32,
            args: TyList::EMPTY,
        });
        let tuple = p.product(p.list(&[Ty::I32, projection]), None);
        let wrapped = p.product(p.list(&[tuple, Ty::BOOL]), None);
        let reference = p.intern_ty(&TyData::Ref {
            inner: adt(6),
            mutable: false,
            counted: true,
        });
        let declarations = Decls::new([
            (1, vec![vec![tuple]]),
            (2, vec![vec![tuple]]),
            (3, vec![vec![adt(4)]]),
            (4, vec![vec![adt(3)]]),
            (5, vec![vec![adt(3), reference]]),
            (6, vec![vec![Ty::I32]]),
            (8, vec![vec![wrapped]]),
        ]);
        let mut cache = EnumBoxingCache::default();
        for (raw, expected) in [
            (1, EnumBoxing::ByInstance),
            (2, EnumBoxing::ByInstance),
            (8, EnumBoxing::ByInstance),
            (3, EnumBoxing::Boxed),
            (4, EnumBoxing::Boxed),
            (5, EnumBoxing::Value),
            (6, EnumBoxing::Value),
            (7, EnumBoxing::Value),
            (7, EnumBoxing::Value),
        ] {
            assert_eq!(cache.classify(&p, &declarations, d(raw)), expected);
        }
    }

    #[test]
    fn cached_enum_graph_matches_contextual_value_walk_in_different_query_orders() {
        use super::{EnumBoxing, EnumBoxingCache};
        for seed in 0..64u32 {
            let p = InternPool::new();
            let d = DefId::from_raw;
            let param = |owner, index| {
                p.intern_ty(&TyData::Param(hd_types::ParamRef {
                    owner: d(owner),
                    index,
                }))
            };
            let adt =
                |raw, args: &[Ty]| p.intern_ty(&TyData::Adt(AdtId::Declared(d(raw)), p.list(args)));
            let mut state = seed + 1;
            let mut next = || {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                state
            };
            let declarations = Decls::new((1..=12u32).map(|raw| {
                let first = param(raw, 0);
                let second = param(raw, 1);
                let target = next() % 12 + 1;
                let child = adt(target, &[second, first]);
                let field = match next() % 6 {
                    0 => first,
                    1 => child,
                    2 => p.product(p.list(&[second, child]), Some(first)),
                    3 => p.intern_ty(&TyData::Ref {
                        inner: child,
                        mutable: false,
                        counted: true,
                    }),
                    4 => p.intern_ty(&TyData::Assoc {
                        assoc: d(100),
                        trait_: d(101),
                        self_ty: first,
                        args: TyList::EMPTY,
                    }),
                    _ => adt(target, &[adt(next() % 12 + 1, &[first, second]), second]),
                };
                (raw, vec![vec![], vec![field]])
            }));
            let all: Vec<_> = (1..=12).map(d).collect();
            let (recursive, opaque) = value_graph(&p, &declarations, &all);
            for offset in [0, 5, 11] {
                let mut cache = EnumBoxingCache::default();
                for step in 0..12 {
                    let e = d((step + offset) % 12 + 1);
                    let expected = if recursive.contains(&e) {
                        EnumBoxing::Boxed
                    } else if opaque.contains(&e) {
                        EnumBoxing::ByInstance
                    } else {
                        EnumBoxing::Value
                    };
                    assert_eq!(
                        cache.classify(&p, &declarations, e),
                        expected,
                        "seed {seed}, offset {offset}, declaration {}",
                        e.raw()
                    );
                }
            }
        }
    }

    /// Enum instances for `recursive_instance`: each instance's resolved
    /// payloads by its arguments, and each declaration's boxing.
    struct Instances {
        payloads: Vec<((u32, TyList), Vec<Ty>)>,
        boxing: Vec<(u32, super::EnumBoxing)>,
        /// How many instances the walk expanded.
        expanded: std::cell::Cell<usize>,
    }
    impl LayoutEnv for Instances {
        fn raw_buffer(&self, _def: DefId) -> bool {
            false
        }
        fn has_drop(&self, _def: DefId) -> bool {
            false
        }
        fn enum_variants(&self, def: DefId, args: TyList) -> Option<Vec<Vec<Ty>>> {
            self.expanded.set(self.expanded.get() + 1);
            let found = self.payloads.iter().find(|(k, _)| *k == (def.raw(), args));
            Some(vec![found.map_or_default(|(_, v)| v.clone())])
        }
        fn enum_declared(&self, def: DefId) -> Option<Vec<Vec<Ty>>> {
            self.boxing
                .iter()
                .any(|(d, _)| *d == def.raw())
                .then(Vec::new)
        }
        fn enum_boxing(&self, def: DefId) -> super::EnumBoxing {
            self.boxing
                .iter()
                .find(|(d, _)| *d == def.raw())
                .map_or(super::EnumBoxing::Value, |(_, b)| *b)
        }
        fn recursive_enum(&self, _: DefId, _: TyList) -> bool {
            false
        }
        fn std_kind(&self, _: DefId) -> StdKind {
            StdKind::Other
        }
        fn newtype_base(&self, _: DefId) -> Option<Ty> {
            None
        }
        fn option(&self) -> DefId {
            DefId::from_raw(7)
        }
    }

    #[test]
    fn recursive_instances_follow_resolved_projections() {
        use super::EnumBoxing::{Boxed, ByInstance, Value};
        let p = InternPool::new();
        let d = DefId::from_raw;
        let adt = |def: u32, args: &[Ty]| {
            p.intern_ty(&TyData::Adt(AdtId::Declared(d(def)), p.list(args)))
        };
        let data = |raw: u32| adt(raw, &[]);
        let (number, provider, looping) = (data(20), data(21), data(22));
        let walk = |payloads: Vec<((u32, TyList), Vec<Ty>)>, boxing, def: u32, args: &[Ty]| {
            let env = Instances {
                payloads,
                boxing,
                expanded: std::cell::Cell::new(0),
            };
            let boxed = super::recursive_instance(&p, &env, d(def), p.list(args));
            (boxed, env.expanded.get())
        };
        // 1: `Holder[S] = Full(S::Item) | Empty`; `Item` of Provider is Number.
        let holder = vec![((1, p.list(&[provider])), vec![number])];
        assert_eq!(
            walk(holder, vec![(1, ByInstance)], 1, &[provider]),
            (false, 1)
        );
        // `Item` of Looping is `Holder[Looping]` itself.
        let selfish = vec![((1, p.list(&[looping])), vec![adt(1, &[looping])])];
        assert!(walk(selfish, vec![(1, ByInstance)], 1, &[looping]).0);
        // 2: `Other[S] = O(S::Item)`, Holder's `Item` is `Other[P]` and
        // Other's is `Holder[P]`: a cycle only the two instances show.
        let mutual = vec![
            ((1, p.list(&[provider])), vec![adt(2, &[provider])]),
            ((2, p.list(&[provider])), vec![adt(1, &[provider])]),
        ];
        let both = vec![(1, ByInstance), (2, ByInstance)];
        assert!(walk(mutual.clone(), both.clone(), 1, &[provider]).0);
        assert!(walk(mutual, both, 2, &[provider]).0);
        // A boxed enum is an address and ends the path.
        let through_box = vec![
            ((1, p.list(&[provider])), vec![adt(3, &[])]),
            ((3, TyList::EMPTY), vec![adt(1, &[provider])]),
        ];
        assert!(
            !walk(
                through_box,
                vec![(1, ByInstance), (3, Boxed)],
                1,
                &[provider]
            )
            .0
        );
        // A value enum in a tuple is walked through.
        let in_tuple = vec![
            (
                (1, p.list(&[provider])),
                vec![p.product(p.list(&[Ty::I32, adt(3, &[])]), None)],
            ),
            ((3, TyList::EMPTY), vec![adt(1, &[provider])]),
        ];
        assert!(walk(in_tuple, vec![(1, ByInstance), (3, Value)], 1, &[provider]).0);
        // 4: `Grow[S] = G(S::Item)` whose `Item` at `W^k` is `Grow[W^(k+1)]`,
        // held by Holder: the chain is cut at its second Grow, two
        // expansions after Holder's.
        let w = |t: Ty| adt(23, &[t]);
        let grow = vec![
            ((1, p.list(&[provider])), vec![adt(4, &[w(number)])]),
            ((4, p.list(&[w(number)])), vec![adt(4, &[w(w(number))])]),
            (
                (4, p.list(&[w(w(number))])),
                vec![adt(4, &[w(w(w(number)))])],
            ),
        ];
        assert_eq!(
            walk(grow, vec![(1, ByInstance), (4, ByInstance)], 1, &[provider]),
            (true, 2)
        );
    }

    #[test]
    fn sccs_group_cycles() {
        let comp = super::sccs(&[vec![1], vec![0, 2], vec![2], vec![]]);
        assert_eq!(comp[0], comp[1]);
        assert_ne!(comp[0], comp[2]);
        assert_ne!(comp[2], comp[3]);
    }

    /// `canon` of a function type with a two-key row, the keys interned in
    /// the given order.
    fn fn_canon(flip: bool) -> Hash128 {
        let p = InternPool::new();
        let key = |d: u32| {
            p.intern_ty(&TyData::TraitValue {
                def: DefId::from_raw(d),
                args: TyList::EMPTY,
                bindings: vec![],
            })
        };
        let (a, b) = if flip {
            let b = key(6);
            (key(5), b)
        } else {
            let a = key(5);
            (a, key(6))
        };
        let row = p.row(&hd_types::RowData {
            keys: vec![a, b],
            params: vec![],
        });
        let f = p.intern_ty(&TyData::Fn {
            params: TyList::EMPTY,
            result: Ty::I32,
            row,
            suspends: false,
            inputs: hd_types::Inputs::Fixed,
            deps: hd_types::FnDeps::NONE,
        });
        let ph = |d: DefId| Hash128(u128::from(d.raw()) * 977);
        super::canon(&p, &ph, &mut CanonMemo::default(), f)
    }

    /// `canon` of a tuple of a parameter, an associated projection and a
    /// trait value with a binding, interned in the given order. The owner
    /// ids differ per run; the path hash maps them to the same content.
    fn param_canon(flip: bool) -> Hash128 {
        let p = InternPool::new();
        // Run-local ids: `flip` swaps which raw id names which item.
        let (owner, trait_, assoc, other) = if flip {
            (40, 30, 20, 10)
        } else {
            (10, 20, 30, 40)
        };
        let path = move |d: DefId| {
            let name = match d.raw() {
                x if x == owner => 1u128,
                x if x == trait_ => 2,
                x if x == assoc => 3,
                _ => 4,
            };
            Hash128(name * 977)
        };
        let param = |i: u16| {
            p.intern_ty(&TyData::Param(hd_types::ParamRef {
                owner: DefId::from_raw(owner),
                index: i,
            }))
        };
        let (t0, t1) = if flip {
            let t1 = param(1);
            (param(0), t1)
        } else {
            let t0 = param(0);
            (t0, param(1))
        };
        let proj = p.intern_ty(&TyData::Assoc {
            assoc: DefId::from_raw(assoc),
            trait_: DefId::from_raw(trait_),
            self_ty: t0,
            args: TyList::EMPTY,
        });
        let tv = p.intern_ty(&TyData::TraitValue {
            def: DefId::from_raw(trait_),
            args: TyList::EMPTY,
            bindings: vec![
                (DefId::from_raw(assoc), t1),
                (DefId::from_raw(other), Ty::I32),
            ],
        });
        let tup = p.product(p.list(&[proj, tv]), None);
        super::canon(&p, &path, &mut CanonMemo::default(), tup)
    }

    #[test]
    fn canon_of_params_and_projections_ignores_interning_order() {
        assert_eq!(param_canon(false), param_canon(true));
    }

    #[test]
    fn canon_sees_trait_value_bindings() {
        let p = InternPool::new();
        let tv = |t: Ty| {
            p.intern_ty(&TyData::TraitValue {
                def: DefId::from_raw(1),
                args: TyList::EMPTY,
                bindings: vec![(DefId::from_raw(2), t)],
            })
        };
        let enc = |t: Ty| {
            let ph = |d: DefId| Hash128(u128::from(d.raw()));
            super::canon(&p, &ph, &mut CanonMemo::default(), t)
        };
        assert_ne!(enc(tv(Ty::I32)), enc(tv(Ty::STRING)));
    }

    #[test]
    fn canon_preserves_union_order_duplicates_and_nesting() {
        let p = InternPool::new();
        let union = |members: &[Ty]| p.intern_ty(&TyData::sum(p.list(members)));
        let encode = |t| super::canon(&p, &|_| Hash128(0), &mut CanonMemo::default(), t);
        let ab = union(&[Ty::I32, Ty::STRING]);
        let ba = union(&[Ty::STRING, Ty::I32]);
        let duplicate = union(&[Ty::I32, Ty::I32]);
        let flat = union(&[Ty::I32, Ty::STRING, Ty::BOOL]);
        let nested = union(&[ab, Ty::BOOL]);

        assert_ne!(encode(ab), encode(ba));
        assert_ne!(encode(ab), encode(duplicate));
        assert_ne!(encode(flat), encode(nested));
    }

    #[test]
    fn canon_of_a_row_ignores_interning_order() {
        assert_eq!(fn_canon(false), fn_canon(true));
    }

    /// `T` paired with itself `levels` times over: a tree of 2^levels
    /// leaves, but `levels + 1` distinct types in the pool.
    fn doubled(p: &InternPool, levels: u32) -> Ty {
        (0..levels).fold(Ty::I32, |t, _| p.product(p.list(&[t, t]), None))
    }

    #[test]
    fn canon_walks_distinct_types_not_the_tree() {
        // 2^64 leaves: a tree walk would never end.
        let p = InternPool::new();
        let ph = |d: DefId| Hash128(u128::from(d.raw()));
        let mut memo = CanonMemo::default();
        let deep = doubled(&p, 64);
        let (k, steps) = crate::work::count_type_steps(|| {
            instance_key(
                &p,
                &ph,
                &mut memo,
                DefId::from_raw(1),
                Sub::Body(0),
                &[KeyArg::Canon(deep)],
            )
        });
        // One digest per distinct type.
        assert_eq!(steps, 65);
        assert_eq!(memo.0.len(), 65);
        assert_ne!(k, Hash128(0));
    }

    #[test]
    fn equal_types_built_two_ways_hash_equal() {
        // `((i32, i32), (i32, i32))` from the shared pair, and from two
        // pairs built in another pool in another order: one digest, and
        // one with no memo shared between them.
        let ph = |d: DefId| Hash128(u128::from(d.raw()));
        let p = InternPool::new();
        let shared = doubled(&p, 2);
        let q = InternPool::new();
        let _noise = q.intern_ty(&TyData::sum(q.list(&[Ty::STRING])));
        let pair = |q: &InternPool| q.product(q.list(&[Ty::I32, Ty::I32]), None);
        let (left, right) = (pair(&q), pair(&q));
        let built = q.product(q.list(&[left, right]), None);
        let a = super::canon(&p, &ph, &mut CanonMemo::default(), shared);
        let b = super::canon(&q, &ph, &mut CanonMemo::default(), built);
        assert_eq!(a, b);
        // A warm memo gives the same digest as a cold one.
        let mut memo = CanonMemo::default();
        let _ = super::canon(&q, &ph, &mut memo, left);
        assert_eq!(super::canon(&q, &ph, &mut memo, built), b);
        // And a different type a different one.
        let other = doubled(&p, 3);
        assert_ne!(super::canon(&p, &ph, &mut CanonMemo::default(), other), a);
    }

    #[test]
    fn class_instances_share_one_key() {
        let p = InternPool::new();
        let ph = |d: DefId| Hash128(u128::from(d.raw()) * 7919);
        let push = DefId::from_raw(4);
        let body = Sub::Body(0);
        let m = &mut CanonMemo::default();
        let a = instance_key(&p, &ph, m, push, body, &[KeyArg::Class(A1Class::Ref)]);
        let b = instance_key(&p, &ph, m, push, body, &[KeyArg::Class(A1Class::Ref)]);
        let c = instance_key(&p, &ph, m, push, body, &[KeyArg::Canon(Ty::I32)]);
        assert_eq!(a, b);
        assert_ne!(a, c);
        // An adapter and the last body index never share a key.
        let last = instance_key(&p, &ph, m, push, Sub::Body(u16::MAX), &[]);
        assert_ne!(last, instance_key(&p, &ph, m, push, Sub::Adapter, &[]));
        let mut t = InstanceTable::default();
        let (root, new) = t.push(
            push,
            body,
            TyList::EMPTY,
            &[],
            Growth::FRESH,
            InstId::NONE,
            a,
        );
        assert!(new);
        assert!(
            !t.push(
                push,
                body,
                TyList::EMPTY,
                &[],
                Growth::FRESH,
                InstId::NONE,
                a
            )
            .1
        );
        assert_eq!(t.get(push, body, TyList::EMPTY), Some(root));
        // Plain requests do not consume the generic nesting limit.
        let (inner, _) = t.push(
            push,
            Sub::Body(1),
            TyList::EMPTY,
            &[],
            Growth::FRESH,
            root,
            c,
        );
        assert_eq!(t.chain_len(root), 0);
        assert_eq!(t.chain_len(inner), 0);
        // A specialized instance (A2) sits beside the plain one; the same
        // known closures find it again, other ones make another.
        let k1 = [(2, Hash128(11))];
        let k2 = [(2, Hash128(12))];
        assert_eq!(known_key(a, &[]), a);
        assert_ne!(known_key(a, &k1), known_key(a, &k2));
        let (copy, new) = t.push(
            push,
            body,
            TyList::EMPTY,
            &k1,
            Growth::FRESH,
            root,
            known_key(a, &k1),
        );
        assert!(new && copy != root);
        assert_eq!(t.get_known(push, body, TyList::EMPTY, &k1), Some(copy));
        assert_eq!(t.get_known(push, body, TyList::EMPTY, &k2), None);
        assert_eq!(t.get(push, body, TyList::EMPTY), Some(root));
    }
    #[test]
    fn pathological_plain_request_chains_do_linear_metadata_work() {
        let run = |count: u32| {
            let mut table = InstanceTable::default();
            let mut parent = InstId::NONE;
            for raw in 1..=count {
                let growth = table.growth(parent, TyList::EMPTY, 0, Step::Call);
                assert_eq!(table.request_chain_len(parent, growth), 0);
                let (id, fresh) = table.push(
                    DefId::from_raw(raw),
                    Sub::Body(0),
                    TyList::EMPTY,
                    &[],
                    growth,
                    parent,
                    Hash128(u128::from(raw)),
                );
                assert!(fresh);
                assert_eq!(table.chain_len(id), 0);
                assert_eq!(table.origin.len(), table.len());
                assert_eq!(
                    table.origin[id.idx()],
                    hd_tir::ir::SourceAt::decl(DefId::from_raw(raw))
                );
                parent = id;
            }
            assert_eq!(table.len(), count as usize);
            assert_eq!(table.request_chain_len(parent, Growth::FRESH), 0);
            let work = table.request_work.get();
            assert!(
                work <= 4 * count as usize + 1,
                "{count} requests: {work} visits"
            );
            work
        };
        let small = run(1000);
        let large = run(10000);
        assert!(large <= 11 * small);
    }

    #[test]
    fn chains_count_requests_that_do_not_shrink_and_depth_counts_growth() {
        let pool = InternPool::default();
        let args = pool.list(&[Ty::I32]);
        let mut table = InstanceTable::default();
        let mut serial = 1u32;
        let mut push = |table: &mut InstanceTable, parent, args, depth, step| {
            let item = DefId::from_raw(serial);
            serial += 1;
            let growth = table.growth(parent, args, depth, step);
            let id = table
                .push(
                    item,
                    Sub::Body(0),
                    args,
                    &[],
                    growth,
                    parent,
                    Hash128(u128::from(item.raw())),
                )
                .0;
            (id, growth)
        };
        // A root's arguments, however deep, are written closed: no growth.
        let (root, g) = push(&mut table, InstId::NONE, args, 900, Step::Call);
        assert_eq!((g.grown(), table.chain_len(root)), (0, 0));
        // Calls that shrink, and drop glue reaching parts no deeper,
        // consume neither limit, however long the chain.
        let mut parent = root;
        for depth in (1..900).rev() {
            let (id, g) = push(&mut table, parent, args, depth, Step::Call);
            assert_eq!((g.grown(), table.chain_len(id)), (0, 0));
            let (part, g) = push(&mut table, id, args, depth, Step::Part);
            assert_eq!((g.grown(), table.chain_len(part)), (0, 0));
            parent = part;
        }
        // A call that keeps its depth counts one step each.
        for step in 1..=3 {
            let (id, g) = push(&mut table, parent, args, 1, Step::Call);
            assert_eq!((g.grown(), table.chain_len(id)), (0, step));
            parent = id;
        }
        // A plain bridge carries no type: the next request starts fresh.
        let (plain, _) = push(&mut table, parent, TyList::EMPTY, 0, Step::Call);
        assert_eq!(table.chain_len(plain), 3);
        let (fresh, g) = push(&mut table, plain, args, 500, Step::Call);
        assert_eq!((g.grown(), table.chain_len(fresh)), (0, 1));
        // Each growing step counts its growth and one chain step.
        parent = fresh;
        for step in 1..=u32::from(MAX_DEPTH) {
            let (id, g) = push(&mut table, parent, args, 500 + step, Step::Call);
            assert_eq!((g.grown(), table.chain_len(id)), (step, step + 1));
            parent = id;
        }
        let over = table.growth(parent, args, 500 + u32::from(MAX_DEPTH) + 1, Step::Call);
        assert!(over.grown() > u32::from(MAX_DEPTH));
        // A step down and up again counts its depth past the base.
        let (down, g) = push(&mut table, parent, args, 400, Step::Call);
        assert_eq!((g.grown(), g.counts), (0, false));
        let up = 500 + u32::from(MAX_DEPTH);
        let (_, g) = push(&mut table, down, args, up, Step::Call);
        assert_eq!((g.grown(), g.counts), (u32::from(MAX_DEPTH), true));
        // Drop glue reaching a deeper type grows like a call.
        let (_, g) = push(&mut table, down, args, up + 1, Step::Part);
        assert_eq!((g.grown(), g.counts), (u32::from(MAX_DEPTH) + 1, true));
        // One step that grows by many levels counts them all.
        let (_, g) = push(&mut table, fresh, args, 520, Step::Call);
        assert_eq!((g.grown(), g.counts), (20, true));
    }
    #[test]
    fn pathological_wide_deep_requests_have_linear_metadata_work() {
        let run = |width: u32| {
            let pool = InternPool::default();
            let args = pool.list(&[Ty::I32]);
            let mut table = InstanceTable::default();
            let (root, _) = table.push(
                DefId::from_raw(1),
                Sub::Body(0),
                args,
                &[],
                Growth::FRESH,
                InstId::NONE,
                Hash128(1),
            );
            let mut serial = 2u32;
            for _ in 0..width {
                let mut parent = root;
                for level in 0u32..20 {
                    let growth = table.growth(parent, args, 1 + level, Step::Call);
                    let (id, _) = table.push(
                        DefId::from_raw(serial),
                        Sub::Body(0),
                        args,
                        &[],
                        growth,
                        parent,
                        Hash128(u128::from(serial)),
                    );
                    serial += 1;
                    assert_eq!(table.chain_len(id), level + 1);
                    parent = id;
                }
            }
            assert_eq!(table.len(), (20 * width + 1) as usize);
            let work = table.request_work.get();
            assert!(
                work <= 3 * (20 * width + 1) as usize,
                "width {width}: {work}"
            );
            work
        };
        let small = run(100);
        let large = run(1000);
        assert!(large <= 11 * small);
    }
}
