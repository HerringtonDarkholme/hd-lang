//! The body of a fact lookup whose slot collection proved.

use std::borrow::Cow;

use hd_base::{DefId, Hash128, NotImplemented, Stage, StageResult};
use hd_mono::ProgramEnv;
use hd_tir::ir::{Body, Callee, Tag};
use hd_types::{Ty, TyData, TyList};

use super::Env;

/// Specialize a proven fact slot, preserving the promoted receiver ABI.
/// A missing template or cast leaves the generic lookup intact.
pub(super) fn fact_find_tir(
    env: &Env<'_>,
    def: DefId,
    args: TyList,
    slot: Option<usize>,
    by_value: bool,
    (list, index_trait, option): (DefId, DefId, DefId),
) -> Option<StageResult<(Body, Hash128)>> {
    use hd_tir::ir::{
        ChoiceKind, Coercion, NONE, Place, PlaceRoot, Proj, Providers, ReadMode, TirBuilder,
        local_flags, ref_word,
    };
    let reads = env.reads_fact(def);
    let (raw, hash) = env.checked_body(def)?;
    let pool = env.pool();
    let pick = |t, s, a| Env::select_choice(env, t, s, a);
    let raw = hd_mono::instantiate(pool, env, def, args, Cow::Borrowed(raw), &pick);
    let receiver_ty = *raw
        .local_ty
        .get(*hd_tir::own::params(&raw).first()? as usize)?;
    let ret = *raw.ty.get(*raw.sub_root.first()? as usize)?;
    let (receiver_ty, borrowed) = match pool.get(receiver_ty) {
        TyData::Ref { inner, .. } if by_value => (inner, false),
        TyData::Ref { .. } => (receiver_ty, true),
        _ => (receiver_ty, false),
    };
    let syn = hd_base::NodeIdx::NONE;
    let mut b = TirBuilder::new(def, raw.kind);
    let this = b.local(
        receiver_ty,
        hd_base::Symbol::from_raw(0),
        local_flags::PARAM,
        syn,
    );
    let block = b.open_block();
    let result = if let Some(slot) = slot {
        let (site, callee, targs) = (0..raw.len())
            .filter(|&i| raw.tags[i] == Tag::Call)
            .find_map(|i| {
                let callee @ Callee::Item { def, targs, .. } = raw.callee(i)? else {
                    return None;
                };
                (env.intrinsic(def).as_deref() == Some("downcast_ref"))
                    .then_some((i, callee, targs))
            })?;
        let downcast_ty = raw.ty[site];
        let recv_ty = raw.value_ty(*raw.call_args(site).first()?)?;
        let field_ty = hd_mono::facts::SourceEnv::fact_items_type(env)?;
        let elem_ty = pool.sole_arg(field_ty, list)?;
        // The slot proof names the lookup argument. Only synthesize
        // a cast to that exact type, even if the template changes.
        if pool.list_items(targs).first() != pool.list_items(args).last() {
            return None;
        }
        // `Index::index(&self.items, slot)`: the context proves the
        // literal list complete and the fact in this slot; the index
        // keeps its one bounds check.
        let mut proj = if borrowed {
            vec![Proj::Deref]
        } else {
            Vec::new()
        };
        // `items` is the `*List` every copy of the `Facts` shares.
        proj.extend([Proj::Field(0), Proj::Deref]);
        let place = b.place(&Place {
            root: PlaceRoot::Local(this),
            proj,
        });
        let items_ref = pool.reference(field_ty, false, false);
        let items = b.emit(Tag::Ref, place, ref_word::LOCAL, items_ref, syn);
        let usize_ty = Ty::prim(hd_types::Prim::Usize);
        let index = b.const_value(usize_ty, slot as u64);
        let index_call = Callee::TraitMethod {
            trait_: index_trait,
            method: env.index_method(),
            self_ty: field_ty,
            targs: pool.list(&[usize_ty]),
            choice: (ChoiceKind::Bound, 0),
        };
        let elem_ref = pool.reference(elem_ty, false, false);
        let at = b.call(&index_call, &[items, index], Providers::None, elem_ref, syn);
        let place = b.place(&Place {
            root: PlaceRoot::Value(at),
            proj: vec![Proj::Deref],
        });
        let item = b.emit(Tag::Read, place, ReadMode::Borrow as u32, elem_ty, syn);
        let receiver = b.coerce(Coercion::Weaken, NONE, item, recv_ty, syn);
        let found = b.call(&callee, &[receiver], Providers::None, downcast_ty, syn);
        if reads {
            let ref_ty = pool.sole_arg(downcast_ty, option)?;
            let ty = pool.sole_arg(ret, option)?;
            let reference = b.payload(found, (1, 0), ReadMode::Move, ref_ty, syn);
            let place = b.place(&Place {
                root: PlaceRoot::Value(reference),
                proj: vec![Proj::Deref],
            });
            let value = b.emit(Tag::Read, place, ReadMode::Copy as u32, ty, syn);
            let values = b.refs_record(&[value]);
            b.emit(Tag::NewVariant, 1, values, ret, syn)
        } else {
            found
        }
    } else {
        let values = b.refs_record(&[]);
        b.emit(Tag::NewVariant, 0, values, ret, syn)
    };
    let root = b.close_block(block, Some(result), ret, syn);
    Some(
        b.finish(root, &[])
            .map(|mut body| {
                hd_tir::inline::rechoose(&mut body, &pick);
                (body, *hash)
            })
            .map_err(|e| NotImplemented::bug(Stage::Collect, format!("fact slot body: {e:?}"))),
    )
}
