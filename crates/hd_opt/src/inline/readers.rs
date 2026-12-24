//! A read-only callee can be too costly until the caller's constants
//! are known. As in LLVM `InlineCost`, price the copy after substitution.
//! Bound the callee once at preparation. Each site then proves at most
//! 64 references with the caller's shared static index and fixed link
//! budget. A site that fails any proof keeps its original call.
use super::{InlineHint, Inlined, LOCALLY_HOT_THRESHOLD, OptEnv, Site, lock};
use crate::static_data::{Operation, Statics};
use hd_base::{Hash128, StableHasher};
use hd_tir::ir::{Body, Callee, LocalStores, PlaceRoot, Ref, Tag};
use hd_types::TyData;
use std::cell::OnceCell;
use std::sync::Arc;

#[derive(Clone)]
pub(super) enum Candidate {
    Ready(Arc<Inlined>),
    Reader(Arc<Reader>),
}

impl Candidate {
    pub(super) fn ordinary(self) -> Option<Inlined> {
        match self {
            Self::Ready(copy) => Some(Arc::unwrap_or_clone(copy)),
            Self::Reader(_) => None,
        }
    }
}

pub(super) struct Reader {
    copy: Body,
    hash: Hash128,
    refs: u64,
}

pub(super) fn defer(env: &dyn OptEnv, copy: Body, hash: Hash128) -> Option<Candidate> {
    if !super::copy_metadata_fits(&copy)
        || copy.tags.contains(&Tag::Loop)
        || !env.fits_size(&copy, LOCALLY_HOT_THRESHOLD)
        || super::result_holds_local(env.pool(), &copy)
        || env.writes_beyond_cells(&copy)
        || copy.tags.iter().copied().any(crate::whole::is_point)
    {
        return None;
    }
    let params = hd_tir::own::params(&copy);
    let stores = LocalStores::new(&copy);
    let mut refs = 0u64;
    for (k, t) in env.reference_params(&copy, true)? {
        if k >= 64
            || !matches!(env.pool().get(t), TyData::Ref { mutable: false, .. })
            || !stores[params[k] as usize].is_empty()
        {
            return None;
        }
        refs |= 1 << k;
    }
    // Binding a parameter by substitution cannot give its own cell
    // an address, or keep a captured cell alive for a nested body.
    if refs == 0 {
        return None;
    }
    let mut bound = vec![false; copy.local_ty.len()];
    for (k, &param) in params.iter().take(64).enumerate() {
        bound[param as usize] = refs & (1 << k) != 0;
    }
    if copy.cap_local.iter().any(|l| bound[l.idx()])
        || (0..copy.len()).any(|i| {
            copy.tags[i] == Tag::Ref
                && copy
                    .local_in_place(copy.data[i][0])
                    .is_some_and(|l| bound[l.idx()])
        })
    {
        return None;
    }
    Some(Candidate::Reader(Arc::new(Reader { copy, hash, refs })))
}

pub(super) fn sites(env: &dyn OptEnv, body: &Body) -> Vec<(usize, Arc<Reader>)> {
    let Some(memo) = env.memo() else {
        return Vec::new();
    };
    let mut result = Vec::new();
    for (i, &tag) in body.tags.iter().enumerate() {
        if tag == Tag::Call
            && let Some(Callee::Item { def, targs }) = hd_tir::inline::plain_call(body, i)
            && def != body.item
            && let Some(Some(Candidate::Reader(reader))) = lock(&memo.inlined).get(&(def, targs))
        {
            result.push((i, reader.clone()));
        }
    }
    result
}

impl Reader {
    pub(super) fn discover(&self, body: &Body, c: usize, index: &mut Statics<'_>) {
        for (k, &v) in body.call_args(c).iter().take(64).enumerate() {
            if self.refs & (1 << k) != 0 {
                let _ = index.built_once(body, PlaceRoot::Value(Ref(v)));
            }
        }
    }
}

pub(super) fn inline(
    env: &dyn OptEnv,
    body: &mut Body,
    hash: Hash128,
    mut index: Statics<'_>,
    op: &dyn Fn(hd_base::DefId) -> Operation,
    sites: Vec<(usize, Arc<Reader>)>,
) -> Hash128 {
    let Some(memo) = env.memo() else { return hash };
    let mut copies = Vec::new();
    let mut digest = StableHasher::new("immutable-readers-v1");
    digest.hash(hash);
    let topo = OnceCell::new();
    let cold = OnceCell::new();
    let loans = OnceCell::new();
    for (c, reader) in sites {
        let Some(Callee::Item { def, targs }) = body.callee(c) else {
            continue;
        };
        if lock(&memo.recursive).contains(&(def, targs)) {
            continue;
        }
        let args = body.call_args(c);
        let Some(values) = index.immutable_arguments(body, args, reader.refs) else {
            continue;
        };
        let mut copy = reader.copy.clone();
        if !env.fits_call(body, c, &mut copy) {
            continue;
        }
        memo.note(env, (def, targs));
        let constants: Vec<_> = args
            .iter()
            .take(64)
            .enumerate()
            .filter_map(|(k, &v)| {
                let (ty, bits) = index.literal(body, v)?;
                Some((hd_tir::ir::u32_of(k), ty, bits))
            })
            .collect();
        if !constants.is_empty() {
            env.simplify_given(&mut copy, &[], &constants, &[], 0);
        }
        let params = hd_tir::own::params(&copy);
        let mut into = Statics::for_loads(env.pool(), &|_, _| None, &|_| None, &copy, Some(op));
        for (k, source, v) in values {
            into.bind(params[k] as usize, source, v);
        }
        let used = env.fold_from(&mut copy, into);
        if !used.is_empty()
            && let Some(clean) =
                hd_mono::defaults::fold(&copy, &|_| None, true, env.pool().target())
        {
            copy = clean;
        }
        let threshold = env.site_threshold(InlineHint::Default, body, c, &topo, &cold);
        if !env.fits_size(&copy, threshold) {
            continue;
        }
        let places = env.place_refs(
            body,
            c,
            &copy,
            loans.get_or_init(|| hd_tir::inline::loan_sites(body)),
        );
        copies.push(Site {
            call: c,
            copy,
            by_value: 0,
            by_ref: reader.refs | places,
            places,
            callee: false,
        });
        digest.hash(reader.hash);
        for h in used {
            digest.hash(h);
        }
    }
    // Sites were collected in row order. The splicer expects descending
    // call numbers when building its single renumbering map.
    copies.reverse();
    if copies.is_empty()
        || !hd_tir::inline::inline_calls(body, copies).is_ok_and(|done| done.contains(&true))
    {
        return hash;
    }
    digest.finish()
}
