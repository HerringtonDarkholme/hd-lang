use hd_base::{DefId, NodeIdx};
use hd_mono::opaque::facts;
use hd_tir::ir::{Body, BodyKind, Tag};
use hd_types::{FnDeps, Inputs, InternPool, RowId, Ty, TyData, TyList};

fn signature(pool: &InternPool, result: Ty) -> Ty {
    pool.intern_ty(&TyData::Fn {
        params: TyList::EMPTY,
        result,
        row: RowId::EMPTY,
        suspends: false,
        inputs: Inputs::Fixed,
        deps: FnDeps::NONE,
    })
}

fn closure(pool: &InternPool, sig: Ty, sub: u32) -> Ty {
    pool.intern_ty(&TyData::Closure {
        item: DefId::from_raw(41),
        sub,
        args: TyList::EMPTY,
        sig,
        captures: TyList::EMPTY,
        writes: false,
    })
}

#[test]
fn opaque_facts_keep_sibling_results_when_recovery_metadata_has_no_callable_signature() {
    let pool = InternPool::default();
    let opaque = |site| {
        pool.intern_ty(&TyData::Opaque {
            owner: DefId::from_raw(41),
            site,
            borrows: false,
            args: TyList::EMPTY,
            bound: Ty::BOOL,
        })
    };
    let parent = opaque(7);
    let child = opaque(31);
    let callable = signature(&pool, child);

    // Exercise body-column extraction directly: a source error need not
    // reach monomorphization to leave an absent/poisoned cached signature.
    // The result nodes' tags are deliberately opaque to this metadata reader.
    for unavailable in [Ty::POISON, Ty::I32, closure(&pool, Ty::POISON, 0)] {
        for available in [callable, closure(&pool, callable, 1)] {
            let mut body = Body::new(DefId::from_raw(41), BodyKind::Fn);
            body.tags = vec![Tag::Closure, Tag::Closure, Tag::Poison, Tag::Poison];
            body.ty = vec![unavailable, available, Ty::I32, Ty::STRING];
            body.data = vec![[0, 0], [1, 0], [0, 0], [0, 0]];
            body.syn = vec![NodeIdx::NONE; 4];
            body.extra = vec![0]; // Empty, non-instantiating capture record.
            body.sub_root = vec![2, 3];

            let rows = |declared| {
                facts(&pool, &body, declared)
                    .into_iter()
                    .map(|fact| (fact.site, fact.opaque, fact.hidden, fact.syn))
                    .collect::<Vec<_>>()
            };
            assert_eq!(rows(None), vec![(31, child, Ty::STRING, NodeIdx::NONE)]);
            assert_eq!(
                rows(Some(parent)),
                vec![
                    (7, parent, Ty::I32, NodeIdx::NONE),
                    (31, child, Ty::STRING, NodeIdx::NONE),
                ]
            );
        }
    }
}
