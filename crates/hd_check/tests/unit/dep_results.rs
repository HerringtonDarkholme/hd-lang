mod returned_variable_tests {
    use hd_check::testing::{Var, returned_origins};

    #[test]
    fn linked_origins_are_indexed_in_linear_width_and_depth() {
        for depth in [1u32, 20] {
            let mut small = 0;
            for width in [1_000u32, 10_000] {
                let mut links = Vec::new();
                for branch in 0..width {
                    let mut previous = Var::Life(0);
                    for level in 0..depth {
                        let next = Var::Life(1 + branch * depth + level);
                        links.push((previous, next));
                        previous = next;
                    }
                }
                let mut work = 0;
                let result = returned_origins(&[Var::Life(0)], &links, || work += 1);
                assert_eq!(result.len(), (width * depth + 1) as usize);
                assert!(!result.contains(&Var::Held));
                if width == 1_000 {
                    small = work;
                } else {
                    assert!(work <= 10 * small);
                }
            }
        }
    }
}

mod line_up_tests {
    use hd_base::DefId;
    use hd_check::testing::{Key, Layouts, line_up, line_up_with};
    use hd_types::{InternPool, ParamRef, Ty, TyData};

    fn tuple(pool: &InternPool, elems: &[Ty]) -> Ty {
        pool.product(pool.list(elems), None)
    }

    #[test]
    fn doubling_pairs_are_checked_once() {
        let pool = InternPool::new();
        let lifetimed = |_: DefId| false;
        let ls = Layouts::new(pool.types(), DefId::from_raw(2), &lifetimed);
        for depth in [13, 26] {
            let mut pair = [Ty::I32, Ty::BOOL];
            for _ in 0..depth {
                pair = pair.map(|t| tuple(&pool, &[t, t]));
            }
            for call in [false, true] {
                let mut work = 0;
                let keys = line_up_with(&ls, pair[0], pair[1], call, || work += 1);
                assert_eq!(keys, Some(Vec::new()));
                assert_eq!(work, depth + 1);
            }
            let mismatch = tuple(&pool, &[pair[1], pair[1], Ty::I32]);
            assert!(line_up(&ls, pair[0], mismatch).is_none());
        }
    }

    #[test]
    fn repeated_pairs_rebase_declared_slots_but_keep_parameter_keys() {
        let pool = InternPool::new();
        let p = ParamRef {
            owner: DefId::from_raw(1),
            index: 0,
        };
        let param = pool.intern_ty(&TyData::Param(p));
        let r = pool.reference(Ty::I32, false, false);
        let d = tuple(&pool, &[r, param]);
        let t = tuple(&pool, &[r, r]);
        let lifetimed = |_: DefId| false;
        let ls = Layouts::new(pool.types(), DefId::from_raw(2), &lifetimed);
        assert_eq!(
            line_up(&ls, tuple(&pool, &[d, d]), tuple(&pool, &[t, t])),
            Some(vec![
                Key::Decl(0),
                Key::Param(p, 0),
                Key::Decl(1),
                Key::Param(p, 0)
            ])
        );
        let wide = tuple(&pool, &vec![r; 1_000]);
        assert_eq!(
            line_up(&ls, wide, wide),
            Some((0..1_000).map(Key::Decl).collect())
        );
    }

    #[test]
    fn a_cached_pair_still_obeys_the_type_depth_limit() {
        let pool = InternPool::new();
        let shallow = tuple(&pool, &[Ty::I32]);
        let mut deep = shallow;
        for _ in 0..hd_base::limits::TYPE_DEPTH {
            deep = tuple(&pool, &[deep]);
        }
        let root = tuple(&pool, &[shallow, deep]);
        let lifetimed = |_: DefId| false;
        let ls = Layouts::new(pool.types(), DefId::from_raw(2), &lifetimed);
        assert!(line_up(&ls, root, root).is_none());
    }

    /// [`line_up`] keys a type on its own stack: a declared type 1,000
    /// levels deep, a local reference beside the next level at each, with
    /// a type parameter at the bottom, lines up with its instance on a
    /// 96 KiB thread.
    #[test]
    fn a_line_up_at_the_type_depth_fits_a_small_stack() {
        std::thread::Builder::new()
            // cost: one 96 KiB thread for this test.
            .stack_size(96 << 10)
            .spawn(|| {
                let pool = InternPool::new();
                let r = pool.reference(Ty::I32, false, false);
                let p = ParamRef {
                    owner: DefId::from_raw(1),
                    index: 0,
                };
                let mut deep = (pool.intern_ty(&TyData::Param(p)), r);
                for _ in 1..hd_base::limits::TYPE_DEPTH {
                    let pair = |x| pool.product(pool.list(&[r, x]), None);
                    deep = (pair(deep.0), pair(deep.1));
                }
                let lifetimed = |_: DefId| false;
                let ls = Layouts::new(pool.types(), DefId::from_raw(2), &lifetimed);
                let keys = line_up(&ls, deep.0, deep.1).expect("the two line up");
                let n = hd_base::limits::TYPE_DEPTH as usize;
                assert_eq!(keys.len(), n);
                assert_eq!(keys[n - 2], Key::Decl(n - 2));
                assert_eq!(keys[n - 1], Key::Param(p, 0));
            })
            .expect("thread")
            .join()
            .expect("no stack overflow");
    }
}

mod projection_lifetime_tests {
    use hd_base::{DefId, HashMap};
    use hd_check::testing::{Layouts, with_checker_items};
    use hd_resolve::{Generic, Item, ItemData, TraitData};
    use hd_types::{ParamRef, TyData, TyList};

    #[test]
    fn a_thousand_projection_lifetimes_share_bound_queries_on_a_small_stack() {
        std::thread::Builder::new()
            .stack_size(96 << 10)
            // cost: one 96 KiB thread for this generated projection-chain test.
            .spawn(|| {
                for lifetime in [0, 7] {
                    with_checker_items(
                        |names| {
                            let p = names.pool.types();
                            let shelf = names.item("app.main", "Shelf");
                            let out = names.member(shelf, hd_intern::PathKind::Member, "Out");
                            let holder = names.item("app.main", "Holder");
                            let bound = p.intern_ty(&TyData::TraitValue {
                                def: shelf,
                                args: p.list(&[hd_resolve::lifetime_arg(p)]),
                                bindings: Vec::new(),
                            });
                            let mut life = Generic::plain(names.syms.intern("a"));
                            life.lifetime = true;
                            let mut tr = Item::new(
                                shelf,
                                names.syms.intern("Shelf"),
                                true,
                                ItemData::Trait(TraitData::default()),
                            );
                            tr.generics.push(life);
                            let associated = Item::new(
                                out,
                                names.syms.intern("Out"),
                                true,
                                ItemData::AssocType {
                                    owner: shelf,
                                    bounds: vec![bound],
                                    bound_lifetimes: vec![vec![1]],
                                },
                            );
                            let mut t = Generic::plain(names.syms.intern("T"));
                            t.bounds.push(bound);
                            t.bound_lifetimes.push(vec![lifetime]);
                            let mut root = Item::new(
                                holder,
                                names.syms.intern("Holder"),
                                true,
                                ItemData::Builtin(hd_resolve::TypeAttrs::default()),
                            );
                            root.generics.push(t);
                            vec![tr, associated, root]
                        },
                        |ck| {
                            let p = ck.pool();
                            let shelf = ck.cx().names.item("app.main", "Shelf");
                            let assoc =
                                ck.cx()
                                    .names
                                    .member(shelf, hd_intern::PathKind::Member, "Out");
                            let owner = ck.cx().names.item("app.main", "Holder");
                            let other = ck.cx().names.item("app.main", "Other");
                            let lifetimed = |_: DefId| false;
                            let ls = Layouts::new(p, ck.cx().names.known.suspend, &lifetimed);
                            for depth in [100, 1000] {
                                let mut root =
                                    p.intern_ty(&TyData::Param(ParamRef { owner, index: 0 }));
                                for _ in 0..depth {
                                    root = p.intern_ty(&TyData::Assoc {
                                        assoc,
                                        trait_: shelf,
                                        self_ty: root,
                                        args: p.list(&[hd_resolve::lifetime_arg(p)]),
                                    });
                                }
                                let wanted = if lifetime == 0 {
                                    Vec::new()
                                } else {
                                    vec![u32::from(lifetime)]
                                };
                                assert_eq!(
                                    hd_types::work::count_type_nodes(
                                        || ck.proj_lifetimes(&ls, root)
                                    ),
                                    (wanted, 2 * depth + 1)
                                );
                                let mut memo = HashMap::default();
                                let ids = if lifetime == 0 {
                                    Vec::new()
                                } else {
                                    vec![vec![u32::from(lifetime)]]
                                };
                                assert_eq!(
                                    hd_types::work::count_type_nodes(
                                        || ck.bound_ids_in(&ls, root, shelf, &mut memo)
                                    ),
                                    (ids.clone(), depth + 1)
                                );
                                assert_eq!(
                                    hd_types::work::count_type_nodes(
                                        || ck.bound_ids_in(&ls, root, shelf, &mut memo)
                                    ),
                                    (ids, 0)
                                );
                                assert_eq!(
                                    hd_types::work::count_type_nodes(
                                        || ck.bound_ids_in(&ls, root, other, &mut memo)
                                    ),
                                    (Vec::<Vec<u32>>::new(), 1)
                                );
                                let scalar = p.product(TyList::EMPTY, None);
                                assert!(ck.proj_lifetimes(&ls, scalar).is_empty());
                            }
                        },
                    );
                }
            })
            .unwrap()
            .join()
            .unwrap();
    }
}

mod implementation_slot_tests {
    use hd_base::DefId;
    use hd_check::testing::{Checker, Layouts, with_checker_items};
    use hd_resolve::{ImplKind, Item, ItemData};
    use hd_types::{Ty, TyData};

    #[test]
    fn nonborrowing_opaque_metadata_does_not_invent_trait_lifetimes() {
        with_checker_items(
            |names| {
                let implementation = names.item("app.main", "implementation");
                let opaque = names.pool.intern_ty(&TyData::Opaque {
                    owner: implementation,
                    site: 0,
                    args: hd_types::TyList::EMPTY,
                    bound: Ty::I32,
                    borrows: false,
                });
                vec![Item::new(
                    implementation,
                    names.syms.intern("implementation"),
                    false,
                    ItemData::Impl {
                        trait_: names.item("app.main", "Trait"),
                        trait_args: names.pool.list(&[opaque]),
                        trait_lifetimes: vec![],
                        self_lifetimes: vec![],
                        trait_slots: vec![],
                        self_ty: Ty::I32,
                        methods: vec![],
                        assoc: vec![],
                        assoc_lifetimes: vec![],
                        by: None,
                        kind: ImplKind::Written,
                        fills_defaults: false,
                        literal_default: false,
                        self_head_params: false,
                        skips: vec![],
                    },
                )]
            },
            |ck| {
                let pool = ck.pool();
                let lifetimed = |_: DefId| false;
                let layouts = Layouts::new(pool, ck.cx().names.known.suspend, &lifetimed);
                let implementation = ck.cx().names.item("app.main", "implementation");
                let implementation_slots = std::hint::black_box(Checker::implementation_slots);
                for mutable in [false, true] {
                    let reference = pool.reference(Ty::I32, mutable, false);
                    assert_eq!(
                        implementation_slots(ck, &layouts, implementation, Ty::I32, &[reference]),
                        (vec![vec![], vec![None]], 0),
                    );
                }
            },
        );
    }
}

mod call_proof_cache_tests {
    use hd_base::DefId;
    use hd_check::testing::{Layouts, StaticProofQueries, with_checker};

    #[test]
    fn repeated_static_proof_queries_do_no_proof_work_as_the_cache_grows() {
        for repeats in [1, 20] {
            let mut small = 0;
            for width in [100, 1000] {
                with_checker(|checker| {
                    let no_lifetimes = |_: DefId| false;
                    let layouts = Layouts::new(
                        checker.pool(),
                        checker.cx().names.known.suspend,
                        &no_lifetimes,
                    );
                    let mut queries = StaticProofQueries::default();
                    let mut run = || {
                        for life in 0..width {
                            let result = checker
                                .static_proof_query(&layouts, life, &mut queries)
                                .expect("trivial proofs have no static obligations");
                            assert!(result.is_empty());
                        }
                    };
                    let ((), cold) = hd_check::work::count_scan_work(&mut run);
                    let ((), warm) = hd_check::work::count_scan_work(|| {
                        for _ in 0..repeats {
                            run();
                        }
                    });
                    let entries = queries.entries();
                    assert!(cold > 0);
                    assert_eq!(warm, 0, "memo hits do not rewalk a proof");
                    assert_eq!(
                        entries, width as usize,
                        "caller variables remain distinct memo keys"
                    );
                    if width == 100 {
                        small = cold;
                    } else {
                        assert!(cold <= 10 * small);
                    }
                });
            }
        }
    }

    #[test]
    fn missing_generic_metadata_has_no_written_callable_inputs() {
        use hd_resolve::{FnSig, Generic};
        use hd_types::{RowId, Ty, TyData};
        with_checker(|checker| {
            let pool = checker.pool();
            let reference = pool.reference(Ty::I32, false, false);
            let inputs = pool.product(pool.list(&[reference]), None);
            let row = pool.intern_ty(&TyData::Row(RowId::EMPTY));
            let bound = pool.intern_ty(&TyData::TraitValue {
                def: checker.cx().names.known.fn_trait,
                args: pool.list(&[inputs, Ty::I32, row]),
                bindings: Vec::new(),
            });
            let mut generic = Generic::plain(checker.cx().names.syms.intern("F"));
            generic.bounds.push(bound);
            generic.bound_lifetimes.push(vec![7]);
            let signature = FnSig::simple(vec![generic], Vec::new(), Ty::VOID);
            assert_eq!(checker.bound_inputs(&signature, 0), &[7]);
            assert!(checker.bound_inputs(&signature, 1).is_empty());
            assert!(checker.bound_inputs(&signature, u16::MAX).is_empty());
            let empty = FnSig::simple(Vec::new(), Vec::new(), Ty::VOID);
            assert!(checker.bound_inputs(&empty, 0).is_empty());
        });
    }
}

mod exclusive_path_tests {
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_check::testing::{exclusive_paths, exclusive_terminal_bases};
    use hd_tir::ir::{
        Body, BodyKind, Coercion, NONE, Place, PlaceRoot, Proj, ReadMode, Ref, Tag, TirBuilder,
        local_flags,
    };
    use hd_types::{Ty, TyList};

    const AT: NodeIdx = NodeIdx::NONE;
    const NODE: Ty = Ty(29_000);

    fn builder() -> TirBuilder {
        TirBuilder::new(DefId::from_raw(1), BodyKind::Fn)
    }
    fn read(b: &mut TirBuilder, root: PlaceRoot, proj: Vec<Proj>) -> Ref {
        let word = b.place(&Place { root, proj });
        b.emit(Tag::Read, word, ReadMode::Use as u32, NODE, AT)
    }
    fn finish(b: TirBuilder, root: Ref) -> Body {
        b.finish_tolerating(root, &[], &[22])
            .expect("structural path test")
    }

    #[test]
    fn fragments_preserve_local_and_global_roots_and_projection_order() {
        for global in [false, true] {
            let mut b = builder();
            let block = b.open_block();
            let local = b.local(NODE, Symbol::NONE, local_flags::PARAM, AT);
            let root = if global {
                PlaceRoot::Global(DefId::from_raw(8), NODE)
            } else {
                PlaceRoot::Local(local)
            };
            let first = read(&mut b, root, vec![Proj::Deref, Proj::Field(0)]);
            let transparent = b.coerce(Coercion::Identity, NONE, first, NODE, AT);
            let next = read(
                &mut b,
                PlaceRoot::Value(transparent),
                vec![Proj::Deref, Proj::Field(1)],
            );
            let word = b.place(&Place {
                root: PlaceRoot::Value(next),
                proj: vec![Proj::Deref, Proj::Field(2)],
            });
            let end = b.close_block(block, None, Ty::VOID, AT);
            let b = finish(b, end);
            assert_eq!(
                exclusive_paths(&b, &[word]),
                vec![Some(Place {
                    root,
                    proj: vec![
                        Proj::Deref,
                        Proj::Field(0),
                        Proj::Deref,
                        Proj::Field(1),
                        Proj::Deref,
                        Proj::Field(2)
                    ],
                })]
            );
        }
    }

    #[test]
    fn row_adaptation_and_non_place_values_are_barriers() {
        let mut b = builder();
        let block = b.open_block();
        let local = b.local(NODE, Symbol::NONE, local_flags::PARAM, AT);
        let value = read(&mut b, PlaceRoot::Local(local), vec![]);
        let adapted = b.coerce(Coercion::RowAdapt, TyList::EMPTY.0, value, NODE, AT);
        let constant = b.const_value(Ty::I32, 7);
        let opaque = b.prim(0, &[], NODE, AT);
        let words = [adapted, constant, opaque].map(|v| {
            b.place(&Place {
                root: PlaceRoot::Value(v),
                proj: vec![],
            })
        });
        let end = b.close_block(block, None, Ty::VOID, AT);
        let b = finish(b, end);
        assert_eq!(exclusive_paths(&b, &words), vec![None, None, None]);
    }

    #[test]
    fn terminal_accesses_mark_shared_coercion_tails_once() {
        for depth in [20, 20_000] {
            for width in [100, 1_000] {
                let mut b = builder();
                let block = b.open_block();
                let local = b.local(NODE, Symbol::NONE, local_flags::PARAM, AT);
                let mut tail = read(&mut b, PlaceRoot::Local(local), vec![]);
                for _ in 0..depth {
                    tail = b.coerce(Coercion::Identity, NONE, tail, NODE, AT);
                }
                let ends: Vec<_> = (0..width)
                    .map(|_| read(&mut b, PlaceRoot::Value(tail), vec![Proj::Field(0)]))
                    .collect();
                let end = b.close_block(block, None, Ty::VOID, AT);
                let b = finish(b, end);
                let (bases, scans) =
                    hd_check::work::count_scan_work(|| exclusive_terminal_bases(&b));
                assert!(ends.iter().all(|i| !bases[i.0 as usize]));
                assert!(bases[tail.0 as usize]);
                assert_eq!(
                    scans,
                    (b.len() + depth) as u64,
                    "one census and each shared coercion once"
                );
            }
        }
    }

    #[test]
    fn shared_transparent_tails_are_indexed_once_in_width_and_depth() {
        for depth in [2, 20, 20_000] {
            for width in [100, 1_000] {
                let mut b = builder();
                let block = b.open_block();
                let local = b.local(NODE, Symbol::NONE, local_flags::PARAM, AT);
                let mut tail = read(&mut b, PlaceRoot::Local(local), vec![]);
                for _ in 0..depth {
                    tail = read(&mut b, PlaceRoot::Value(tail), vec![]);
                    tail = b.coerce(Coercion::Identity, NONE, tail, NODE, AT);
                }
                let words: Vec<_> = (0..width)
                    .map(|_| {
                        b.place(&Place {
                            root: PlaceRoot::Value(tail),
                            proj: vec![Proj::Deref, Proj::Field(1)],
                        })
                    })
                    .collect();
                let end = b.close_block(block, None, Ty::VOID, AT);
                let b = finish(b, end);
                let (paths, scans) =
                    hd_check::work::count_scan_work(|| exclusive_paths(&b, &words));
                assert!(paths.iter().all(|p| p.as_ref()
                    == Some(&Place {
                        root: PlaceRoot::Local(local),
                        proj: vec![Proj::Deref, Proj::Field(1)]
                    })));
                assert_eq!(
                    scans,
                    (b.len() + 4 * width) as u64,
                    "one body index plus one query and its returned projections"
                );
            }
        }
    }

    #[test]
    fn shared_projected_invalid_tails_stop_at_the_cached_barrier() {
        let mut b = builder();
        let block = b.open_block();
        let mut tail = b.prim(0, &[], NODE, AT);
        for field in 0..20 {
            tail = read(&mut b, PlaceRoot::Value(tail), vec![Proj::Field(field)]);
        }
        let width = 1_000;
        let word = b.place(&Place {
            root: PlaceRoot::Value(tail),
            proj: (0..20_000).map(Proj::Field).collect(),
        });
        let words = vec![word; width];
        let end = b.close_block(block, None, Ty::VOID, AT);
        let b = finish(b, end);
        let (paths, scans) = hd_check::work::count_scan_work(|| exclusive_paths(&b, &words));
        assert!(paths.iter().all(Option::is_none));
        assert_eq!(scans, (b.len() + width) as u64);
    }

    #[test]
    fn projected_chains_charge_only_the_returned_projection_words() {
        let mut b = builder();
        let block = b.open_block();
        let local = b.local(NODE, Symbol::NONE, local_flags::PARAM, AT);
        let mut tail = read(&mut b, PlaceRoot::Local(local), vec![]);
        let depth = 20;
        for field in 0..depth {
            tail = read(&mut b, PlaceRoot::Value(tail), vec![Proj::Field(field)]);
        }
        let word = b.place(&Place {
            root: PlaceRoot::Value(tail),
            proj: vec![],
        });
        let end = b.close_block(block, None, Ty::VOID, AT);
        let b = finish(b, end);
        let (paths, scans) = hd_check::work::count_scan_work(|| exclusive_paths(&b, &[word]));
        assert_eq!(
            paths,
            vec![Some(Place {
                root: PlaceRoot::Local(local),
                proj: (0..depth).map(Proj::Field).collect()
            })]
        );
        assert_eq!(scans, (b.len() + 2 * depth as usize + 2) as u64);
    }
}

mod runtime_site_tests {
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_check::testing::runtime_sites;
    use hd_tir::ir::{
        Body, BodyKind, Place, PlaceRoot, Proj, ReadMode, Ref, Tag, TirBuilder, local_flags,
        ref_word,
    };
    use hd_types::{InternPool, Ty, TyData, Types};

    const AT: NodeIdx = NodeIdx::NONE;

    fn reference(pool: &InternPool, inner: Ty, counted: bool) -> Ty {
        pool.intern_ty(&TyData::Ref {
            inner,
            mutable: true,
            counted,
        })
    }

    /// `&mut` of `root`'s place `proj`, of type `ty`.
    fn lend(b: &mut TirBuilder, root: PlaceRoot, proj: Vec<Proj>, ty: Ty) -> Ref {
        let word = b.place(&Place { root, proj });
        b.emit(Tag::Ref, word, ref_word::LOCAL | ref_word::MUT, ty, AT)
    }

    fn finish(b: TirBuilder, root: Ref) -> Body {
        b.finish_tolerating(root, &[], &[22])
            .expect("runtime site test")
    }

    /// A reference parameter's own dereference crosses nothing of its own:
    /// the argument's loan holds it for the call
    /// (`ref.excl.alias.call-loan`, `ref.excl.alias.untracked-path`), so
    /// `&mut self.items` takes no loan, through the parameter or a whole
    /// read of it. A `*mut` parameter, one the body reassigns or a closure
    /// captures, a local reference, and a second dereference keep theirs.
    #[test]
    fn a_reference_parameters_own_dereference_takes_no_loan() {
        let pool = InternPool::default();
        let thin = reference(&pool, Ty::I32, false);
        let nested = reference(&pool, thin, false);
        let counted = reference(&pool, Ty::I32, true);
        let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
        let block = b.open_block();
        let param = |b: &mut TirBuilder, ty, flags| {
            PlaceRoot::Local(b.local(ty, Symbol::NONE, local_flags::PARAM | flags, AT))
        };
        let lent = param(&mut b, thin, 0);
        let through_pointer = param(&mut b, counted, 0);
        let assigned = param(&mut b, thin, local_flags::ASSIGNED);
        let captured = param(&mut b, thin, local_flags::CAPTURED);
        let twice = param(&mut b, nested, 0);
        let local = PlaceRoot::Local(b.local(thin, Symbol::NONE, 0, AT));
        let field = vec![Proj::Deref, Proj::Field(0)];
        let mut expect = Vec::new();
        let mut check = |b: &mut TirBuilder, root, proj, site| {
            expect.push((lend(b, root, proj, thin), site));
        };
        check(&mut b, lent, field.clone(), false);
        check(&mut b, through_pointer, field.clone(), true);
        check(&mut b, assigned, field.clone(), true);
        check(&mut b, captured, field.clone(), true);
        check(&mut b, local, field.clone(), true);
        check(&mut b, twice, vec![Proj::Deref, Proj::Deref], true);
        let whole = b.place(&Place {
            root: lent,
            proj: Vec::new(),
        });
        let read = b.emit(Tag::Read, whole, ReadMode::Use as u32, thin, AT);
        check(&mut b, PlaceRoot::Value(read), field, false);
        let end = b.close_block(block, None, Ty::VOID, AT);
        let body = finish(b, end);
        let sites = runtime_sites(&body, Types::of(&pool));
        for (r, site) in expect {
            assert_eq!(sites[r.0 as usize], site, "%{}", r.0);
        }
    }

    #[test]
    fn only_a_marked_site_triggers_the_call_loan_walk() {
        hd_check::testing::with_checker(|ck| {
            let thin = ck.pool().reference(Ty::I32, true, false);
            for width in [1_000, 10_000] {
                for crossing in [false, true] {
                    let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
                    let block = b.open_block();
                    let param = b.local(thin, Symbol::NONE, local_flags::PARAM, AT);
                    let local = b.local(thin, Symbol::NONE, 0, AT);
                    for i in 0..width {
                        let root = if crossing && i + 1 == width {
                            local
                        } else {
                            param
                        };
                        lend(&mut b, PlaceRoot::Local(root), vec![Proj::Deref], thin);
                    }
                    let end = b.close_block(block, None, Ty::VOID, AT);
                    let body = finish(b, end);
                    let sites = runtime_sites(&body, ck.pool());
                    let (args, work) =
                        hd_check::work::count_scan_work(|| ck.lent_args(&body, &sites));
                    assert!(args.is_empty());
                    assert_eq!(work, if crossing { body.len() as u64 } else { 0 });
                }
            }
        });
    }

    /// One look per local and per instruction, plus each place's steps:
    /// linear at 1,000 and 10,000 references through parameters.
    #[test]
    fn runtime_sites_cost_linear_work_at_width_10000() {
        let pool = InternPool::default();
        let thin = reference(&pool, Ty::I32, false);
        let mut costs = Vec::new();
        for width in [1000, 10_000] {
            let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
            let block = b.open_block();
            for _ in 0..width {
                let p = b.local(thin, Symbol::NONE, local_flags::PARAM, AT);
                lend(
                    &mut b,
                    PlaceRoot::Local(p),
                    vec![Proj::Deref, Proj::Field(0)],
                    thin,
                );
            }
            let end = b.close_block(block, None, Ty::VOID, AT);
            let body = finish(b, end);
            let (sites, work) =
                hd_check::work::count_scan_work(|| runtime_sites(&body, Types::of(&pool)));
            assert!(sites.iter().all(|s| !s));
            assert_eq!(work, (body.local_ty.len() + body.len()) as u64);
            costs.push(work);
        }
        assert!(costs[1] <= 11 * costs[0], "{costs:?}");
    }
}
