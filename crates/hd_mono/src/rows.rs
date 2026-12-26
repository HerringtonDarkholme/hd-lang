//! Row parameters: a row-polymorphic body is compiled once, whatever keys its
//! row argument lists, and takes those keys' providers in a context
//! (`req.poly.one-body`, `crates/hd_mono/DESIGN.md` §12.4).

use hd_base::DefId;
use hd_types::{InternPool, Ty, TyData, TyList};

use crate::ProgramEnv;

/// The open row: each row-polymorphic instance uses it for its row
/// parameters, including inherited impl parameters. Its keys
/// arrive in the context rather than specializing the body.
const ROW: u32 = hd_types::CANON_MARKERS + 1;

/// The open row (see [`ROW`]).
#[must_use]
pub fn open_row(pool: &InternPool) -> Ty {
    pool.intern_ty(&TyData::Canon(ROW))
}

/// Whether a row key is the open row, whose keys only a context names.
pub(crate) fn is_open_key(pool: &InternPool, k: Ty) -> bool {
    matches!(pool.get(k), TyData::Canon(n) if n == ROW)
}

/// Whether an item or its parent declares a row parameter (`$R`): it takes the
/// context of those rows' keys.
#[must_use]
pub fn has_row_params(env: &dyn ProgramEnv, def: DefId) -> bool {
    env.generic_rows(env.generics_owner(def))
        .into_iter()
        .any(|r| r)
}

/// An instance's arguments with polymorphic row arguments made open.
/// Trait-owner arguments stay concrete because they select an implementation.
#[must_use]
pub fn rowless(pool: &InternPool, env: &dyn ProgramEnv, def: DefId, args: TyList) -> TyList {
    if !has_row_params(env, def) {
        return args;
    }
    let owner = env.generics_owner(def);
    let fixed = env.parent(owner).map_or(0, |(parent, n)| {
        if env.impl_head(parent).is_none() {
            n
        } else {
            0
        }
    });
    let open = open_row(pool);
    let mut all = pool.list_items(args).to_vec();
    for (j, row) in env
        .generic_rows(env.generics_owner(def))
        .into_iter()
        .enumerate()
    {
        if j >= fixed
            && row
            && let Some(a) = all.get_mut(j)
        {
            *a = open;
        }
    }
    pool.list(&all)
}
