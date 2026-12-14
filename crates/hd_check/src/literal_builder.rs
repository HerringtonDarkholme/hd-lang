//! List and map literals as builders (spec/lang/05-expressions.md,
//! `expr.list.builder` and `expr.map.builder`): a literal whose type
//! implements `std.iter.FromListLiteral` or `FromMapLiteral` is that
//! type's `literal_with_capacity` of its written items, then one
//! `literal_push` per item, `literal_extend` per spread and
//! `literal_insert` per entry, in order, as Swift's
//! `ExpressibleByArrayLiteral` and Rust's `FromIterator` with `Extend`
//! build a collection. Each item is checked against the trait's item
//! type, or joins the least common type of the items where nothing fixes
//! that type ([`Ck::build_literal`]). A literal with no expected type
//! builds the trait's `@literal_default` implementation
//! (`annot.literal-default.use`).
//!
//! A comprehension, a tuple's rest and a call's variadic tail build the
//! same way ([`Builder`]), with items the caller already checked.

use hd_base::{LocalId, StageResult};
use hd_diag::Code;
use hd_intern::PathKind;
use hd_syntax::{NodeRef, SyntaxKind};
use hd_tir::ir::ReadMode;
use hd_tir::ir::{Callee, ChoiceKind, NONE, Ref, Tag};
use hd_types::solver::{Answer, TraitRef};
use hd_types::{Prim, Ty, TyData, VarKind};

use crate::body::{Ck, ExpectPosition};
use crate::refs::{Place, Root};

/// The type a literal builds, with its trait arguments when the literal
/// default's implementation gives them.
pub(crate) struct Target {
    pub(crate) ty: Ty,
    pub(crate) targs: Option<Vec<Ty>>,
    /// The requested target remains the diagnostic subject if selection falls back.
    pub(crate) report_root: Option<Ty>,
    /// An expected target's already obtained proof; default targets still
    /// use the ordinary required-bound path.
    proof: Option<(TraitRef, Answer)>,
}

/// A literal's checked item, in element order: a written item's
/// arguments (one, or a map entry's key and value), or a spread.
enum Item<'t> {
    Written(Vec<Ref>, NodeRef<'t>),
    Spread(Spread, NodeRef<'t>),
}

/// A spread's operand value, of type `ty`, which yields `item`s.
#[derive(Clone, Copy)]
struct Spread {
    value: Ref,
    ty: Ty,
    item: Ty,
}

/// A value of `ty` being built through `trait_` (`FromListLiteral` or
/// `FromMapLiteral`): held in `local`, at scope `depth`, extended by the
/// trait's methods with the trait arguments `targs` its impl fixes.
#[derive(Clone)]
pub(crate) struct Builder {
    pub(crate) trait_: hd_base::DefId,
    pub(crate) ty: Ty,
    pub(crate) targs: Vec<Ty>,
    choice: (ChoiceKind, u32),
    pub(crate) local: LocalId,
    depth: usize,
}

impl Ck<'_, '_> {
    /// The type a list or map literal builds through `trait_`'s builder
    /// methods, given what is expected of it: the expected type, or its
    /// optional payload, when it implements the trait, else the trait's
    /// `@literal_default` target, which then meets the expected type as
    /// any value does. `None` when std declares no default.
    pub(crate) fn literal_target(
        &mut self,
        trait_: hd_base::DefId,
        want: Option<Ty>,
    ) -> StageResult<Option<Target>> {
        let pool = self.pool();
        // An optional expected type expects its payload, which the value
        // then converts to, as for any literal.
        let want = self.literal_want(want).map(|mut w| {
            w = self.infer.shallow(pool, w);
            while let Some(inner) = self.option_arg(w) {
                w = self.infer.shallow(pool, inner);
            }
            w
        });
        if let Some(w) = want
            && w != Ty::NEVER
            && !pool.has_poison(w)
            && !matches!(pool.get(w), TyData::Infer(_))
            && let Some(target) = self.builds(trait_, w)?
        {
            return Ok(Some(target));
        }
        Ok(self.literal_default(trait_).map(|(_, ty, targs)| Target {
            ty,
            targs: Some(targs),
            report_root: want,
            proof: None,
        }))
    }

    /// The `@literal_default` implementation of `trait_`, its target and
    /// its arguments of `trait_`, with fresh parameters that inference
    /// then fixes (`annot.literal-default.use`).
    pub(crate) fn literal_default(
        &mut self,
        trait_: hd_base::DefId,
    ) -> Option<(hd_base::DefId, Ty, Vec<Ty>)> {
        let pool = self.pool();
        let imp = self.cx.lookup.literal_default_of(trait_)?;
        let hd_resolve::ItemData::Impl {
            self_ty,
            trait_args,
            ..
        } = imp.data
        else {
            return None;
        };
        let vars: Vec<Ty> = (imp.generics.iter())
            .map(|_| self.infer.fresh(pool, VarKind::General))
            .collect();
        let targs = (pool.list_items(trait_args).iter())
            .map(|&t| pool.subst_owner(t, imp.def, &vars))
            .collect();
        Some((imp.def, pool.subst_owner(self_ty, imp.def, &vars), targs))
    }

    /// Whether `c` implements `trait_` for some item type, or may once
    /// inference knows more.
    fn builds(&mut self, trait_: hd_base::DefId, c: Ty) -> StageResult<Option<Target>> {
        let pool = self.pool();
        let n = self.cx.lookup.item(trait_).map_or(0, |i| i.generics.len());
        let mut args: Vec<Ty> = (0..n)
            .map(|_| self.infer.fresh(pool, VarKind::General))
            .collect();
        let snap = self.infer.snapshot();
        let tref = TraitRef {
            trait_,
            self_ty: c,
            args: pool.list(&args),
        };
        let answer = self.solve(tref)?;
        self.infer.rollback(snap);
        // A committed implementation still establishes the target and its
        // item types when a nested bound fails. Only absence of a selected
        // implementation permits the existing literal-default fallback.
        if matches!(&answer, Answer::Fails(info) if info.chain.is_empty()) {
            return Ok(None);
        }
        let learned = match &answer {
            Answer::Holds { learned, .. } | Answer::Stalled { learned, .. } => Some(learned),
            Answer::Fails(info) => Some(&info.learned),
            _ => None,
        };
        if let Some(learned) = learned {
            // Retain the raw RHS occurrence, not its resolved type: an
            // opaque slot already bound by an earlier return stays strict.
            // cost: List/Map builder arity is at most two, so these are
            // at most two linear scans of the existing answer equations.
            for arg in &mut args {
                if let TyData::Infer(var) = pool.get(*arg)
                    && let Some((_, rhs)) = learned.iter().find(|(v, _)| *v == var)
                {
                    *arg = *rhs;
                }
            }
        }
        Ok(Some(Target {
            ty: c,
            targs: Some(args),
            report_root: Some(c),
            proof: Some((tref, answer)),
        }))
    }

    /// Normalize ordinary item contexts only after their selected proof has
    /// committed its equations. Hidden return occurrences remain invariant.
    pub(crate) fn resolve_literal_arguments(&self, args: &mut [Ty]) {
        let pool = self.pool();
        // cost: builder arity is at most two. Each existing iterative resolve
        // visits distinct DAG nodes, using the inference table's shared memo;
        // the existing strict-occurrence guard also walks a DAG, not a tree.
        for arg in args {
            if !self.strict_opaque_return(*arg) {
                *arg = self.infer.resolve(pool, *arg);
            }
        }
    }

    /// Starts building a value of `c` through `trait_`: its
    /// `literal_with_capacity(capacity)`, held in a local the builder's
    /// calls extend in place. The trait's arguments are `targs` where the
    /// literal default's implementation gives them, so the items' types
    /// reach the target's parameters with no wait on its bounds, else
    /// fresh variables the implementation the solver picks fixes.
    pub(crate) fn start_builder(
        &mut self,
        trait_: hd_base::DefId,
        Target {
            ty: c,
            targs,
            report_root,
            proof,
        }: Target,
        capacity: Ref,
        n: NodeRef<'_>,
    ) -> StageResult<Builder> {
        let pool = self.pool();
        let names = self.cx.names;
        let arity = self.cx.lookup.item(trait_).map_or(0, |i| i.generics.len());
        let expected = proof.is_some();
        let mut targs: Vec<Ty> = targs.unwrap_or_else(|| {
            (0..arity)
                .map(|_| self.infer.fresh(pool, VarKind::General))
                .collect()
        });
        let mut default_args = None;
        let root = report_root.unwrap_or(c);
        let cause = self.construction_cause(n.index(), c);
        let outer_site = self.report_site.replace(cause);
        let checked = (|| {
            let ev = if let Some((tref, answer)) = proof {
                self.require_root_answer_noting(tref, answer, n, Code::UnsatisfiedTraitBound, root)?
            } else {
                let tl = pool.list(&targs);
                default_args = Some(tl);
                self.require_root_bound_noting(
                    TraitRef {
                        trait_,
                        self_ty: c,
                        args: tl,
                    },
                    n,
                    Code::UnsatisfiedTraitBound,
                    root,
                    crate::body::BoundReportKind::Constructor,
                )?
            };
            Ok::<_, hd_base::NotImplemented>(ev)
        })();
        self.report_site = outer_site;
        let ev = checked?;
        if expected {
            self.resolve_literal_arguments(&mut targs);
        }
        let tl = default_args.unwrap_or_else(|| pool.list(&targs));
        let choice = self.choice_of(ev.as_ref());
        let empty = Callee::TraitMethod {
            trait_,
            method: names.member(trait_, PathKind::Member, "literal_with_capacity"),
            self_ty: c,
            targs: tl,
            choice,
        };
        let (v, _) = self.emit_call(&empty, &[capacity], c, false, false, n);
        self.report_origins
            .set_value(v, Some(cause), self.open_trials != 0);
        let (local, depth) = self.hold(v, c, n);
        Ok(Builder {
            trait_,
            ty: c,
            targs,
            choice,
            local,
            depth,
        })
    }

    /// Starts `bd`'s value, still empty, again with room for `capacity`
    /// items, as a comprehension does once its round count is known.
    pub(crate) fn builder_reserve(&mut self, bd: &Builder, capacity: Ref, n: NodeRef<'_>) {
        let pool = self.pool();
        let empty = Callee::TraitMethod {
            trait_: bd.trait_,
            method: (self.cx.names).member(bd.trait_, PathKind::Member, "literal_with_capacity"),
            self_ty: bd.ty,
            targs: pool.list(&bd.targs),
            choice: bd.choice,
        };
        let (v, _) = self.emit_call(&empty, &[capacity], bd.ty, false, false, n);
        self.b.set(bd.local, v, n.index());
    }

    /// A `&mut` of the value `bd` builds, for one of its calls.
    fn builder_receiver(&mut self, bd: &Builder, n: NodeRef<'_>) -> Ref {
        let pool = self.pool();
        let place = Place {
            root: Root::Local(bd.local, bd.depth),
            path: vec![],
            ty: bd.ty,
        };
        let rty = pool.reference(self.resolved(bd.ty), true, false);
        let recv = self.make_ref(&place, true, rty, n);
        self.local_receiver(recv)
    }

    /// `bd`'s `method` (`literal_push`, `literal_insert`) of `args`, which
    /// the caller checked against the trait's item types.
    pub(crate) fn builder_add(&mut self, bd: &Builder, method: &str, args: &[Ref], n: NodeRef<'_>) {
        self.builder_method(bd, (method, &[]), args, n);
    }

    /// `bd`'s `method` of type arguments `method_targs` and `args`.
    fn builder_method(
        &mut self,
        bd: &Builder,
        (method, method_targs): (&str, &[Ty]),
        args: &[Ref],
        n: NodeRef<'_>,
    ) {
        let pool = self.pool();
        let recv = self.builder_receiver(bd, n);
        let mut targs = bd.targs.clone();
        targs.extend_from_slice(method_targs);
        let callee = Callee::TraitMethod {
            trait_: bd.trait_,
            method: self.cx.names.member(bd.trait_, PathKind::Member, method),
            self_ty: bd.ty,
            targs: pool.list(&targs),
            choice: bd.choice,
        };
        let mut all = vec![recv];
        all.extend_from_slice(args);
        self.emit_call(&callee, &all, Ty::VOID, false, false, n);
    }

    /// The value `bd` built.
    pub(crate) fn builder_value(&mut self, bd: &Builder, n: NodeRef<'_>) -> Ref {
        let value = self.b.get(bd.local, ReadMode::Use, bd.ty, n.index());
        let cause = self.report_origins.local(bd.local);
        self.report_origins
            .set_value(value, cause, self.open_trials != 0);
        value
    }

    /// A list of type `list_ty` (`List[T]`, which the default
    /// `FromListLiteral` builds) of `items`, already checked as `T`s.
    pub(crate) fn list_of(
        &mut self,
        items: &[Ref],
        list_ty: Ty,
        n: NodeRef<'_>,
    ) -> StageResult<Ref> {
        let parts: Vec<(Ref, bool)> = items.iter().map(|&x| (x, false)).collect();
        self.list_of_parts(&parts, list_ty, n)
    }

    /// A list of type `list_ty` of `parts` in order: an item, or, with
    /// `true`, a spread of an `Iterable` of items (`literal_extend`).
    pub(crate) fn list_of_parts(
        &mut self,
        parts: &[(Ref, bool)],
        list_ty: Ty,
        n: NodeRef<'_>,
    ) -> StageResult<Ref> {
        let trait_ = self.cx.names.known.from_list_literal;
        let written = parts.iter().filter(|p| !p.1).count();
        let count = u64::try_from(written).unwrap_or(u64::MAX);
        let capacity = self.b.const_value(Ty::prim(Prim::Usize), count);
        let target = Target {
            ty: list_ty,
            targs: None,
            report_root: None,
            proof: None,
        };
        let bd = self.start_builder(trait_, target, capacity, n)?;
        for &(x, spread) in parts {
            if spread {
                let t = self.b.ty_of(x);
                self.builder_method(&bd, ("literal_extend", &[t]), &[x], n);
            } else {
                self.builder_add(&bd, "literal_push", &[x], n);
            }
        }
        Ok(self.builder_value(&bd, n))
    }

    /// `[items]` or, when `map`, `{entries}` built as a value of `c`
    /// through `trait_` (`expr.list.builder`, `expr.map.builder`):
    /// `literal_with_capacity` of the written items, then each item's
    /// call on the value in order.
    ///
    /// An item type that nothing fixes, such as the default `List[T]`'s,
    /// is the least common type of the items (`types.lct.sites`): every
    /// item is checked first, in element order, then the site closes and
    /// the calls build the value, so an item checked before a later one
    /// widened the site converts as well (`expr.list.spread.inferred`).
    /// A spread whose items have the final item type moves its operand
    /// in through `literal_extend`; any other converts each item it
    /// yields as a written one would (`expr.list.spread.convert`).
    /// Cost: one check per item, one call per item and per spread, and a
    /// loop per converting spread.
    pub(crate) fn build_literal(
        &mut self,
        n: NodeRef<'_>,
        kids: &[NodeRef<'_>],
        (trait_, map): (hd_base::DefId, bool),
        target: Target,
    ) -> StageResult<(Ref, Ty)> {
        let c = target.ty;
        let written = kids
            .iter()
            .filter(|k| k.kind() != SyntaxKind::SpreadExpr)
            .count();
        let capacity = self
            .b
            .const_value(Ty::prim(Prim::Usize), u64::try_from(written).unwrap_or(0));
        let bd = self.start_builder(trait_, target, capacity, n)?;
        let parts = self.joined_items(&bd.targs.clone(), &mut Vec::new(), &mut |this, sites| {
            this.literal_items(kids, map, sites, c)
        })?;
        let add = if map {
            "literal_insert"
        } else {
            "literal_push"
        };
        for part in parts {
            match part {
                Item::Written(args, k) => self.builder_add(&bd, add, &args, k),
                Item::Spread(value, operand) => self.builder_spread(&bd, value, operand)?,
            }
        }
        Ok((self.builder_value(&bd, n), c))
    }

    /// `run` over one least-common-type site per type in `targs` that
    /// nothing fixes yet (`types.lct.sites`), or the type itself where it
    /// is fixed; each site closes, and its type then solves its variable.
    fn joined_items<R>(
        &mut self,
        targs: &[Ty],
        sites: &mut Vec<Ty>,
        run: &mut dyn FnMut(&mut Self, &[Ty]) -> StageResult<R>,
    ) -> StageResult<R> {
        let Some((&t, rest)) = targs.split_first() else {
            return run(self, sites);
        };
        let mut site = t;
        let out = self.join_site(Some(t), |this, s| {
            site = s;
            sites.push(s);
            let out = this.joined_items(rest, sites, run);
            sites.pop();
            out
        })?;
        if site != t {
            let pool = self.pool();
            let _ = self.infer.unify(pool, t, site);
        }
        Ok(out)
    }

    /// Checks the items `kids` of a literal building `c`, in order, each
    /// against its site in `sites` (`T`, or `K` and `V` when `map`).
    fn literal_items<'t>(
        &mut self,
        kids: &[NodeRef<'t>],
        map: bool,
        sites: &[Ty],
        c: Ty,
    ) -> StageResult<Vec<Item<'t>>> {
        let mut items = Vec::with_capacity(kids.len());
        for &k in kids {
            if map {
                let [key, value] = k.parts();
                let (kr, kt) = self.stored_expr(key, Some(sites[0]), "as this map key")?;
                let kr = self.coerce(kr, kt, sites[0], key, "map key", ExpectPosition::General);
                let (vr, vt) = self.stored_expr(value, Some(sites[1]), "as this map value")?;
                let vr = self.coerce(
                    vr,
                    vt,
                    sites[1],
                    value,
                    "map value",
                    ExpectPosition::General,
                );
                items.push(Item::Written(vec![kr, vr], k));
            } else if k.kind() == SyntaxKind::SpreadExpr {
                let [operand] = k.parts();
                if let Some(spread) = self.spread_operand(operand, sites[0], c)? {
                    items.push(Item::Spread(spread, operand));
                }
            } else {
                let (r, t) = self.stored_expr(k, Some(sites[0]), "in this list")?;
                let r = self.coerce(r, t, sites[0], k, "list element", ExpectPosition::General);
                items.push(Item::Written(vec![r], k));
            }
        }
        Ok(items)
    }

    /// A spread's operand, evaluated once in element order
    /// (`expr.list.spread.once`): an `Iterable` value, whose item type
    /// joins the site `elem` (`expr.list.spread.inferred`). `None` for a
    /// value that never exists, or one already reported, such as items
    /// that do not join the site.
    fn spread_operand(
        &mut self,
        operand: NodeRef<'_>,
        elem: Ty,
        c: Ty,
    ) -> StageResult<Option<Spread>> {
        let pool = self.pool();
        let site = self.joins.is_site(elem);
        let (r, t) = self.expr(operand, (!site).then_some(c))?;
        let resolved = self.resolved(self.infer.resolve(pool, t));
        if resolved == Ty::NEVER || pool.has_poison(resolved) {
            return Ok(None);
        }
        // `expr.list.spread.type`: the operand is iterable. One whose type
        // is still open is required to be when the spread builds.
        let item = if matches!(pool.get(resolved), TyData::Infer(_)) {
            self.infer.fresh(pool, VarKind::General)
        } else if let Some(item) = self.iterable_item(resolved)? {
            item
        } else {
            let msg = format!(
                "in spread: expected an iterable value, found {}",
                self.show(resolved)
            );
            self.err(Code::TypeMismatch, operand, &msg);
            return Ok(None);
        };
        if site && !self.join_spread(item, elem, operand, "list spread") {
            return Ok(None);
        }
        Ok(Some(Spread {
            value: r,
            ty: t,
            item,
        }))
    }

    /// The item type of `Iterable` value type `ty`, when it has one.
    fn iterable_item(&mut self, ty: Ty) -> StageResult<Option<Ty>> {
        let pool = self.pool();
        let snap = self.infer.snapshot();
        let item = self.infer.fresh(pool, VarKind::General);
        let goal = TraitRef {
            trait_: self.cx.names.known.iterable,
            self_ty: ty,
            args: pool.list(&[item]),
        };
        if let Answer::Holds { learned, .. } = self.solve(goal)? {
            let _ = self.infer.unify_batch(pool, &learned);
            Ok(Some(self.infer.resolve(pool, item)))
        } else {
            self.infer.rollback(snap);
            Ok(None)
        }
    }

    /// Adds `spread`'s items to `bd`'s value, its item type now final. Items
    /// of that type move in with the operand (`literal_extend`), as Rust's
    /// `extend` takes its iterable; others each convert as a written item
    /// does (`expr.list.spread.convert`), in a loop over the operand's
    /// cursor: `into_iter`, then `next` until `.None`.
    fn builder_spread(
        &mut self,
        bd: &Builder,
        spread: Spread,
        operand: NodeRef<'_>,
    ) -> StageResult<()> {
        let pool = self.pool();
        let elem = bd.targs[0];
        let item = self.resolved(self.infer.resolve(pool, spread.item));
        let target = self.resolved(self.infer.resolve(pool, elem));
        if item == target || pool.has_poison(item) || pool.has_poison(target) {
            // `literal_extend`'s bound `I < Iterable[T]`: an operand whose
            // type was open, such as an integer literal's, meets it here,
            // once inference closes that type.
            let ty = self.resolved(self.infer.resolve(pool, spread.ty));
            let goal = TraitRef {
                trait_: self.cx.names.known.iterable,
                self_ty: ty,
                args: pool.list(&[target]),
            };
            self.require_ref_as(goal, operand, Code::UnsatisfiedTraitBound)?;
            self.builder_method(bd, ("literal_extend", &[ty]), &[spread.value], operand);
            return Ok(());
        }
        let at = operand.index();
        let iterable = self.cx.names.known.iterable;
        let (it, it_ty, _) =
            self.trait_call_inferred(iterable, "into_iter", spread.value, spread.ty, &[], operand)?;
        let it_ty = self.normalize_deep(it_ty)?;
        let it_ty = self.resolved(self.infer.resolve(pool, it_ty));
        if pool.has_poison(it_ty) {
            return Ok(());
        }
        let cursor = self.cursor_ref(it, it_ty, operand);
        let cursor_ty = self.b.ty_of(cursor);
        let name = self.cx.names.syms.intern("$spread");
        let held = (self.b).local(cursor_ty, name, hd_tir::ir::local_flags::ASSIGNED, at);
        self.set_local(held, cursor, at);
        let lp = self.b.open_loop();
        let round = self.b.open_block();
        let cur = self.b.get(held, ReadMode::Use, cursor_ty, at);
        let iterator = self.cx.names.known.iterator;
        let (next, _) = self.trait_call_args(iterator, "next", cur, it_ty, &[], operand)?;
        let some = self.b.open_block();
        let value = self.b.payload(next, (1, 0), ReadMode::Use, item, at);
        let value = self.coerce(
            value,
            item,
            elem,
            operand,
            "list spread",
            ExpectPosition::General,
        );
        self.builder_add(bd, "literal_push", &[value], operand);
        let some = self.b.close_block(some, None, Ty::VOID, at);
        let none = self.b.open_block();
        self.b.emit(Tag::Break, lp.0.raw(), NONE, Ty::NEVER, at);
        let none = self.b.close_block(none, None, Ty::NEVER, at);
        let arms = self.b.refs_record(&[Ref(1), some, none]);
        self.b.emit(Tag::SwitchTag, next.0, arms, Ty::VOID, at);
        let round = self.b.close_block(round, None, Ty::VOID, at);
        self.b.close_loop(lp, round, Ty::VOID, at);
        Ok(())
    }
}
