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

use hd_base::StageResult;
use hd_diag::Code;
use hd_intern::PathKind;
use hd_syntax::{NodeRef, SyntaxKind};
use hd_tir::ir::{Callee, Ref};
use hd_types::solver::{Answer, TraitRef};
use hd_types::{AdtId, Prim, Ty, TyData, VarKind};

use crate::body::Ck;
use crate::call::{Args, TraitTarget};
use crate::refs::{Place, Root};

impl Ck<'_, '_> {
    /// The type a list or map literal builds through `trait_`'s builder
    /// methods, given what is expected of it: the expected type, or its
    /// optional payload, when it implements the trait, else the trait's `@literal_default` target
    /// when nothing is known of the expected type. `None` leaves the
    /// literal to the built-in `List` and `Map` lowering, which reports a
    /// mismatch with an expected type that is neither.
    pub(crate) fn literal_target(
        &mut self,
        trait_: hd_base::DefId,
        want: Option<Ty>,
    ) -> StageResult<Option<Ty>> {
        let pool = self.pool();
        let builtin = [self.cx.names.known.list, self.cx.names.known.map];
        let is_builtin = |t: Ty| match pool.get(t) {
            TyData::Adt(AdtId::Declared(def), _) => builtin.contains(&def),
            _ => false,
        };
        // An optional expected type expects its payload, which the value
        // then converts to, as for any literal.
        let want = self.literal_want(want).map(|mut w| {
            w = self.infer.shallow(pool, w);
            while let Some(inner) = self.option_arg(w) {
                w = self.infer.shallow(pool, inner);
            }
            w
        });
        match want.map(|w| (w, pool.get(w))) {
            Some((w, _)) if w == Ty::NEVER || pool.has_poison(w) || is_builtin(w) => {
                return Ok(None);
            }
            Some((_, TyData::Infer(_))) | None => {}
            Some((w, _)) => return Ok(self.builds(trait_, w)?.then_some(w)),
        }
        Ok(self
            .literal_default(trait_)
            .map(|(_, target)| target)
            .filter(|t| !is_builtin(*t)))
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
        let written = kids
            .iter()
            .filter(|k| k.kind() != SyntaxKind::SpreadExpr)
            .count();
        let capacity = self
            .b
            .const_value(Ty::prim(Prim::Usize), u64::try_from(written).unwrap_or(0));
        let empty = Callee::TraitMethod {
            trait_,
            method: names.member(trait_, PathKind::Member, "literal_with_capacity"),
            self_ty: c,
            targs: tl,
            choice,
        };
        let (v, _) = self.emit_call(&empty, &[capacity], c, false, false, n);
        let (l, depth) = self.hold(v, c, n);
        for &k in kids {
            let (name, positional) = if map {
                ("literal_insert", k.parts::<2>().to_vec())
            } else if k.kind() == SyntaxKind::SpreadExpr {
                ("literal_extend", k.parts::<1>().to_vec())
            } else {
                ("literal_push", vec![k])
            };
            // The value's own place, which each call extends in place.
            let place = Place {
                root: Root::Local(l, depth),
                path: vec![],
                ty: c,
            };
            let rty = pool.reference(self.resolved(c), true, false);
            let recv = self.make_ref(&place, true, rty, k);
            let recv = self.local_receiver(recv);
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
                    args: targs.clone(),
                },
                Some((recv, choice)),
                &args,
                k,
                (false, Some(Ty::VOID)),
            )?;
        }
        Ok((self.b.get(l, c, n.index()), c))
    }
}
