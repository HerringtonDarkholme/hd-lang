//! Instance keys, A1 classes and layout facts over the full type
//! representation (`crates/hd_mono/DESIGN.md` §13.2, §13.3; `crates/hd_wasm/DESIGN.md` §15.1, §15.2;
//! `docs/compiler/data-structures.md` §3.22).

use crate::marks::Value;
use hd_base::HashMap;
use hd_base::SliceSort as _;
use hd_base::{DefId, Hash128, InstId, StableHasher};
use hd_types::AdtId;

use hd_types::{InternPool, Prim, Ty, TyData, TyList};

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

/// The per-program instance table (`docs/compiler/data-structures.md` §3.22),
/// in the collector's order (`selfhost/src/mono/instances.hd`).
#[derive(Default, Debug)]
pub struct InstanceTable {
    pub item: Vec<DefId>,
    pub sub: Vec<Sub>,
    pub args: Vec<TyList>,
    /// The known closures of a specialized instance; empty for a plain one.
    pub known: Vec<Known>,
    /// The omitted defaults and the marks each instance is specialized on.
    pub defaults: Vec<Box<[(u32, Value)]>>,
    /// The instance that first requested it, `NONE` for a root. Collection
    /// is breadth-first, so the parents spell a shortest chain from a root.
    pub parent: Vec<InstId>,
    /// The first requesting user instruction on the instantiation path.
    /// Std and generated edges inherit it. A declaration is the fallback
    /// for a root without an instruction; never part of an instance key.
    pub origin: Vec<hd_tir::ir::SourceAt>,
    pub key: Vec<Hash128>,
    /// Per instance, bit k: it receives its value parameter k lent, decided
    /// once after the whole-program pass ([`crate::Collected::decide_lending`]);
    /// empty until then.
    pub lent: Vec<u64>,
    /// The instances with no known closure and no default, by what they are.
    pub(crate) plain: HashMap<(DefId, Sub, TyList), InstId>,
}

// Provenance is one 12-byte value per instance, not part of its key.
const _: () = assert!(core::mem::size_of::<hd_tir::ir::SourceAt>() == 12);

/// How far an instance's type arguments may grow along its chain (§13.4).
pub const MAX_DEPTH: u8 = 32;

impl InstanceTable {
    /// What instance `id` receives lent ([`InstanceTable::lent`]); none
    /// before lending is decided.
    #[must_use]
    pub fn lent(&self, id: InstId) -> u64 {
        self.lent.get(id.idx()).copied().unwrap_or(0)
    }

    /// The plain instance of `item`'s code `sub` at `args`, if collected.
    #[must_use]
    pub fn get(&self, item: DefId, sub: Sub, args: TyList) -> Option<InstId> {
        self.plain.get(&(item, sub, args)).copied()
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
    use super::{A1Class, CanonMemo, KeyArg, LayoutEnv, StdKind, Sub, instance_key, strip_newtype};
    use hd_base::{DefId, Hash128};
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
    }
}
