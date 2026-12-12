//! List and map literals as builders (spec/lang/05-expressions.md,
//! `expr.list.builder` and `expr.map.builder`): a literal whose type
//! implements `std.iter.FromListLiteral` or `FromMapLiteral` is that
//! type's `literal_with_capacity` of its written items, then one
//! `literal_push` per item, `literal_extend` per spread and
//! `literal_insert` per entry, in order, as Swift's
//! `ExpressibleByArrayLiteral` and Rust's `FromIterator` with `Extend`
//! build a collection. Each item is an argument of its call, so the
//! call checks it against the trait's item type as any argument is
//! checked. A literal with no expected type builds the trait's
//! `@literal_default` implementation (`annot.literal-default.use`).
//!
//! A comprehension, a tuple's rest and a call's variadic tail build the
//! same way ([`Builder`]), with items the caller already checked.

use hd_base::{LocalId, StageResult};
use hd_diag::Code;
use hd_intern::PathKind;
use hd_syntax::{NodeRef, SyntaxKind};
use hd_tir::ir::{Callee, ChoiceKind, Ref};
use hd_types::solver::{Answer, TraitRef};
use hd_types::{Prim, Ty, TyData, VarKind};

use crate::body::Ck;
use crate::call::{Args, TraitTarget};
use crate::refs::{Place, Root};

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
    ) -> StageResult<Option<Ty>> {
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
            && self.builds(trait_, w)?
        {
            return Ok(Some(w));
        }
        Ok(self.literal_default(trait_).map(|(_, target)| target))
    }

    /// The `@literal_default` implementation of `trait_` and its target,
    /// with fresh parameters that inference then fixes
    /// (`annot.literal-default.use`).
    pub(crate) fn literal_default(
        &mut self,
        trait_: hd_base::DefId,
    ) -> Option<(hd_base::DefId, Ty)> {
        let pool = self.pool();
        let imp = self.cx.lookup.literal_default_of(trait_)?;
        let hd_resolve::ItemData::Impl { self_ty, .. } = imp.data else {
            return None;
        };
        let vars: Vec<Ty> = (imp.generics.iter())
            .map(|_| self.infer.fresh(pool, VarKind::General))
            .collect();
        Some((imp.def, pool.subst_owner(self_ty, imp.def, &vars)))
    }

    /// Whether `c` implements `trait_` for some item type, or may once
    /// inference knows more.
    fn builds(&mut self, trait_: hd_base::DefId, c: Ty) -> StageResult<bool> {
        let pool = self.pool();
        let n = self.cx.lookup.item(trait_).map_or(0, |i| i.generics.len());
        let args: Vec<Ty> = (0..n)
            .map(|_| self.infer.fresh(pool, VarKind::General))
            .collect();
        let snap = self.infer.snapshot();
        let answer = self.solve(TraitRef {
            trait_,
            self_ty: c,
            args: pool.list(&args),
        })?;
        self.infer.rollback(snap);
        Ok(!matches!(answer, Answer::Fails(_)))
    }

    /// Starts building a value of `c` through `trait_`: its
    /// `literal_with_capacity(capacity)`, held in a local the builder's
    /// calls extend in place.
    pub(crate) fn start_builder(
        &mut self,
        trait_: hd_base::DefId,
        c: Ty,
        capacity: Ref,
        n: NodeRef<'_>,
    ) -> StageResult<Builder> {
        let pool = self.pool();
        let names = self.cx.names;
        let arity = self.cx.lookup.item(trait_).map_or(0, |i| i.generics.len());
        let targs: Vec<Ty> = (0..arity)
            .map(|_| self.infer.fresh(pool, VarKind::General))
            .collect();
        let tl = pool.list(&targs);
        let ev = self.require_ref_noting(
            TraitRef {
                trait_,
                self_ty: c,
                args: tl,
            },
            n,
            Code::UnsatisfiedTraitBound,
        )?;
        let choice = self.choice_of(ev.as_ref());
        let empty = Callee::TraitMethod {
            trait_,
            method: names.member(trait_, PathKind::Member, "literal_with_capacity"),
            self_ty: c,
            targs: tl,
            choice,
        };
        let (v, _) = self.emit_call(&empty, &[capacity], c, false, false, n);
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
        self.b.get(bd.local, bd.ty, n.index())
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
        let bd = self.start_builder(trait_, list_ty, capacity, n)?;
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
    /// through `trait_`
    /// (`expr.list.builder`, `expr.map.builder`): `literal_with_capacity`
    /// of the written items, then each item's call on the value in order.
    pub(crate) fn build_literal(
        &mut self,
        n: NodeRef<'_>,
        kids: &[NodeRef<'_>],
        (trait_, map): (hd_base::DefId, bool),
        c: Ty,
    ) -> StageResult<(Ref, Ty)> {
        let names = self.cx.names;
        let written = kids
            .iter()
            .filter(|k| k.kind() != SyntaxKind::SpreadExpr)
            .count();
        let capacity = self
            .b
            .const_value(Ty::prim(Prim::Usize), u64::try_from(written).unwrap_or(0));
        let bd = self.start_builder(trait_, c, capacity, n)?;
        for &k in kids {
            let (name, positional) = if map {
                ("literal_insert", k.parts::<2>().to_vec())
            } else if k.kind() == SyntaxKind::SpreadExpr {
                ("literal_extend", k.parts::<1>().to_vec())
            } else {
                ("literal_push", vec![k])
            };
            // The value's own place, which each call extends in place.
            let recv = self.builder_receiver(&bd, k);
            let args = Args {
                positional,
                spread: None,
                after_spread: Vec::new(),
                named: Vec::new(),
                trailing: None,
            };
            self.trait_method_call(
                TraitTarget {
                    trait_,
                    method: names.member(trait_, PathKind::Member, name),
                    self_ty: c,
                    args: bd.targs.clone(),
                },
                Some((recv, bd.choice)),
                &args,
                k,
                (false, Some(Ty::VOID)),
            )?;
        }
        Ok((self.builder_value(&bd, n), c))
    }
}
