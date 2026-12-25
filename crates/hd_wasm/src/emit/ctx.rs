//! Requirement rows and context values (`crates/hd_wasm/DESIGN.md`
//! §23.26, `crates/hd_mono/DESIGN.md` §12.4). A provider is a trait value,
//! `(data, vtable)`. A function with row parameters takes one provider per
//! key its row lists itself, then one context of its row parameters' keys;
//! a function value's code takes one context, whatever its row. Identity
//! subsumption is no instruction; checked nonidentity recipes use row.rs.
//! A context is a counted list buffer of entries (`rt::ctx_elem`), each a key id and a provider holding a count
//! of its data; 0 is the empty context. A key is looked up by its id and
//! the first entry wins, so a context built in front of an open one shadows
//! it. A `$.Context` value is one such buffer, its entries in key order.

use crate::op::Op as I;
use hd_mono::layout::{CanonMemo, canon};
use hd_types::{Ty, TyData, TyList};

use crate::layout::strip_newtype;
use crate::module::Func;
use crate::rt::{CTX_DATA, Helper, ctx_vtable};

/// The id a context gives key `k`: the low bits of its content hash, so
/// `Repo[User]` and `Repo[Post]` have two ids
/// (the canonical requirement-key hash).
pub(crate) fn key_id(input: &crate::Input<'_>, k: Ty) -> i64 {
    let env = input.env;
    let ph = |d: hd_base::DefId| env.path_hash(d);
    let bytes = canon(input.pool, &ph, &mut CanonMemo::default(), k)
        .0
        .to_le_bytes();
    i64::from_le_bytes(bytes[..8].try_into().unwrap_or_default())
}

/// Whether trait method `m`'s vtable slot takes a context: whether its
/// row lists a key, names one of its trait's row parameters, or it has
/// row parameters of its own. Every trait value of the trait shares the
/// shape, so `dyn Runnable[$()]`'s slot takes one too, empty, and a
/// row-polymorphic body compiled once calls `dyn Runnable[$ R]` alike
/// (`trait.dyn.generic-trait`). A dynamic call cannot know the
/// implementation's row, which may list fewer keys, so the slot looks
/// them up by id.
pub(crate) fn slot_ctx(
    pool: &hd_types::InternPool,
    env: &dyn hd_mono::ProgramEnv,
    m: hd_base::DefId,
) -> bool {
    if hd_mono::has_row_params(env, m) {
        return true;
    }
    // Each trait argument a row of one key, the trait's own value: a row
    // parameter's keys then show it, a type parameter's name it.
    let (trait_, n) = env.parent(m).unwrap_or((m, 1));
    let key = pool.intern_ty(&TyData::TraitValue {
        def: trait_,
        args: TyList::EMPTY,
        bindings: vec![],
    });
    let row = pool.row(&hd_types::RowData {
        keys: vec![key],
        params: Vec::new(),
    });
    let probe = vec![pool.intern_ty(&TyData::Row(row)); n.saturating_sub(1)];
    !env.row_keys(m, with_self(pool, pool.list(&probe)))
        .is_empty()
}

/// A trait method's arguments `args` with `Self` first, as the class
/// `REF`: a trait value's is unknown, and no key names it.
fn with_self(pool: &hd_types::InternPool, args: hd_types::TyList) -> hd_types::TyList {
    let mut all = vec![hd_mono::class_ref(pool)];
    all.extend(pool.list_items(args).iter().copied());
    pool.list(&all)
}

/// Reads the provider of key id `id` from the context in local `c` into
/// two fresh locals of `f`, its data and its vtable. The provider is
/// borrowed from the context.
pub(crate) fn ctx_lookup(f: &mut Func, c: u32, id: i64) -> [u32; 2] {
    let [at, d, v] = f.locals([f.ptr(); 3]);
    f.get(c);
    f.op(I::I64Const(id));
    f.helper(Helper::CtxFind);
    f.set(at);
    f.get(at);
    f.addr_load(CTX_DATA);
    f.set(d);
    f.get(at);
    f.addr_load(ctx_vtable(f.target));
    f.set(v);
    [d, v]
}

/// The keys of function type `t`'s row in key order, but its open row, and
/// whether it lists the open row, whose keys only the context names.
pub(crate) fn fn_row(input: &crate::Input<'_>, t: Ty) -> (Vec<Ty>, bool) {
    let (pool, env) = (input.pool, input.env);
    let TyData::Fn { row, .. } = pool.get(strip_newtype(pool, env, pool.fn_view(t))) else {
        // ruled out: asked only for the type of a `Closure` or of the callee
        // of a `CallValue`, which checking types as a function.
        unreachable!("a closure's or a called value's type is a function");
    };
    // ruled out: mono::subst replaces owned row parameters with concrete keys
    // or the open-row key before fn_row is called (req.poly.one-body).
    let open = hd_mono::row_is_open(pool, row);
    let keys: Vec<Ty> = (pool.row_data(row).keys.into_iter())
        .filter(|k| !matches!(pool.get(*k), TyData::Canon(_)))
        .collect();
    (hd_mono::key_order(pool, &|d| env.path_hash(d), keys), open)
}

/// The keys of a context type's row, whole and in key order: the order of
/// a `$.Context` value's entries. `None` for another type.
pub(crate) fn context_keys(input: &crate::Input<'_>, t: Ty) -> Option<Vec<Ty>> {
    let (pool, env) = (input.pool, input.env);
    let TyData::Context(row) = pool.get(strip_newtype(pool, env, t)) else {
        return None;
    };
    let keys = pool.row_data(row).keys;
    Some(hd_mono::key_order(pool, &|d| env.path_hash(d), keys))
}

/// The keys a dynamic call of trait method `method` passes its slot, whose
/// trait value has arguments `targs`, and whether a row argument is the
/// open row.
pub(crate) fn dyn_row(
    input: &crate::Input<'_>,
    method: hd_base::DefId,
    targs: hd_types::TyList,
) -> (Vec<Ty>, bool) {
    let pool = input.pool;
    let keys = input.env.row_keys(method, with_self(pool, targs));
    let open = (pool.list_items(targs).iter()).any(|t| hd_mono::arg_is_open(pool, *t));
    (keys, open)
}
