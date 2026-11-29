//! Closure identities are internal types; validate their embedded signatures.
use hd_check::header::{HeaderCx, private_items};
use hd_check::testing::with_checker_items;
use hd_diag::Code;
use hd_resolve::{Generic, Item, ItemData, TypeAttrs};
use hd_types::{AdtId, FnDeps, Inputs, RowId, Ty, TyData, TyList};

#[test]
fn closure_headers_validate_the_same_signature_bounds_as_function_types() {
    with_checker_items(
        |names| {
            let mut parameter = Generic::plain(names.syms.intern("T"));
            parameter
                .bounds
                .push(names.pool.intern_ty(&TyData::TraitValue {
                    def: names.known.num,
                    args: TyList::EMPTY,
                    bindings: Vec::new(),
                }));
            let mut item = Item::new(
                names.item("app.main", "NeedsNum"),
                names.syms.intern("NeedsNum"),
                false,
                ItemData::Struct(Vec::new(), TypeAttrs::default()),
            );
            item.generics.push(parameter);
            vec![item]
        },
        |checker| {
            let cx = checker.cx();
            let header = HeaderCx {
                names: cx.names,
                lookup: cx.lookup,
                impls: cx.impls,
                global: cx.global,
                solver: cx.solver,
                session: cx.session,
                fuel: cx.fuel,
            };
            let owner = cx.names.item("app.main", "owner");
            let declaration = cx.names.item("app.main", "NeedsNum");
            let probe = cx.names.item("app.main", "probe");
            for argument in [Ty::BOOL, Ty::I32] {
                // This sparse universe declares the bound but supplies no Num impls.
                // Compare an invalid bounded result with a clean primitive signature.
                let result = if argument == Ty::BOOL {
                    cx.names.pool.intern_ty(&TyData::Adt(
                        AdtId::Declared(declaration),
                        cx.names.pool.list(&[argument]),
                    ))
                } else {
                    argument
                };
                let signature = cx.names.pool.intern_ty(&TyData::Fn {
                    params: TyList::EMPTY,
                    result,
                    row: RowId::EMPTY,
                    suspends: false,
                    inputs: Inputs::Fixed,
                    deps: FnDeps::NONE,
                });
                let inspect = |ty| {
                    let item = Item::new(
                        probe,
                        cx.names.syms.intern("probe"),
                        false,
                        ItemData::Binding(ty),
                    );
                    hd_check::work::count_header_types(|| {
                        private_items(&header, &[item])
                            .expect("complete internal signature metadata")
                    })
                };
                let (plain, plain_work) = inspect(signature);
                if argument == Ty::BOOL {
                    assert_eq!(plain.len(), 1);
                    assert_eq!(plain[0].code, Code::UnsatisfiedTraitBound);
                } else {
                    assert!(plain.is_empty());
                }
                for writes in [false, true] {
                    let closure = cx.names.pool.intern_ty(&TyData::Closure {
                        item: owner,
                        sub: 1,
                        args: TyList::EMPTY,
                        sig: signature,
                        captures: TyList::EMPTY,
                        writes,
                    });
                    let (wrapped, wrapped_work) = inspect(closure);
                    assert_eq!(wrapped, plain, "a closure's signature keeps its bounds");
                    assert_eq!(
                        wrapped_work,
                        plain_work + 1,
                        "one closure node then the same signature walk"
                    );
                }
            }
        },
    );
}
