//! Function references (spec/lang/07-functions.md, Generic Function
//! Values and Method References). A path used as a value is an `ItemRef`
//! of the item and its type arguments, instantiated from the expected
//! function type, an explicit list, or the call it is an argument of,
//! then from defaults (`fn.type.generic.*`). A bound reference
//! `value::name` is a closure whose body calls the method on the
//! receiver it captured once (`crates/hd_mono/DESIGN.md` §13.11; old Muse queue
//! Q-R3: `ItemRef` keeps its schema, a bound reference wraps it).
//!
//! The type arguments of an `ItemRef` are the owner's, then the
//! member's own: a function's own; an inherent member's impl arguments,
//! then its own; a trait member's `Self`, the trait's arguments, then its
//! own.

use hd_base::{DefId, NotImplemented, Stage, StageResult};
use hd_diag::{Code, Severity};
use hd_resolve::{FnSig, HeadKind, ItemData};
use hd_syntax::{NodeRef, SyntaxKind};
use hd_tir::ir::ReadMode;
use hd_tir::ir::{Callee, ChoiceKind, NONE, Providers, Ref, Tag, local_flags};
use hd_types::AdtId;
use hd_types::solver::TraitRef;
use hd_types::{Inputs, ParamRef, Prim, RowId, Ty, TyData, TyList, VarKind, with_assoc_args};

use crate::body::{Ck, supertrait_args};
use crate::call::Hit;
use crate::receiver::Receiver;
use crate::ty::Named;

/// Whom a referenced function's other type parameters belong to.
pub enum Owner {
    /// A module-level function.
    Item,
    /// An inherent method or associated function: its impl's arguments.
    Impl { def: DefId, args: Vec<Ty> },
    /// A trait member: `Self`, the trait's arguments, and the evidence
    /// choice once it is known.
    Trait {
        def: DefId,
        self_ty: Ty,
        args: Vec<Ty>,
        choice: Option<(ChoiceKind, u32)>,
    },
}

/// A trait owner's identity, borrowed arguments and current dispatch evidence.
type TraitParts<'a> = (DefId, &'a [Ty], Option<(ChoiceKind, u32)>);

impl Owner {
    /// Dynamic dispatch needs a trait owner; bounds may later settle its choice.
    pub fn trait_parts(&self) -> StageResult<TraitParts<'_>> {
        match self {
            Self::Trait {
                def, args, choice, ..
            } => Ok((*def, args, *choice)),
            Self::Item | Self::Impl { .. } => Err(NotImplemented::bug(
                Stage::Body,
                "dynamic member reference requires a trait owner",
            )),
        }
    }
}

/// A normalized member function type and the fields used to construct it.
/// Consumers need not decode the interned type to recover its function shape.
pub struct MemberFnType {
    pub ty: Ty,
    pub params: TyList,
    pub result: Ty,
    pub row: RowId,
    pub suspends: bool,
    pub inputs: Inputs,
}

/// A referenced function or member with fresh variables for its own
/// type parameters.
pub struct Member {
    pub def: DefId,
    pub sig: FnSig,
    pub vars: Vec<Ty>,
    pub owner: Owner,
}

impl Member {
    /// The argument of parameter `p`: the member's own, or its owner's
    /// (a trait's index 0 is `Self`).
    fn arg_of(&self, p: ParamRef) -> Option<Ty> {
        let i = usize::from(p.index);
        match &self.owner {
            _ if p.owner == self.def => self.vars.get(i).copied(),
            Owner::Impl { def, args } if p.owner == *def => args.get(i).copied(),
            Owner::Trait {
                def, self_ty, args, ..
            } if p.owner == *def => match i {
                0 => Some(*self_ty),
                _ => args.get(i - 1).copied(),
            },
            _ => None,
        }
    }

    /// `t` under the member's instantiation, its own parameters and its
    /// owner's replaced at once, so an argument that names a parameter of
    /// either keeps it.
    pub(crate) fn inst(&self, pool: hd_types::Types<'_>, t: Ty) -> Ty {
        let t = pool.subst(t, &|p| self.arg_of(p));
        match &self.owner {
            Owner::Trait { def, args, .. } => with_assoc_args(pool, t, *def, pool.list(args)),
            Owner::Item | Owner::Impl { .. } => t,
        }
    }

    /// The member's row under its instantiation.
    pub(crate) fn inst_row(&self, pool: hd_types::Types<'_>, r: RowId) -> RowId {
        pool.subst_row(r, &|p| self.arg_of(p))
    }

    /// The call's type arguments: the owner's (a trait's `Self` first,
    /// when `with_self`), then the member's own.
    pub(crate) fn owner_args(&self, with_self: bool) -> Vec<Ty> {
        let mut all = match &self.owner {
            Owner::Item => vec![],
            Owner::Impl { args, .. } => args.clone(),
            Owner::Trait { self_ty, args, .. } => {
                let mut v = Vec::from_iter(with_self.then_some(*self_ty));
                v.extend(args);
                v
            }
        };
        all.extend(&self.vars);
        all
    }

    /// The impl and its arguments, for a member of an impl.
    pub(crate) fn impl_owner(&self) -> Option<(DefId, &[Ty])> {
        match &self.owner {
            Owner::Impl { def, args } => Some((*def, args)),
            Owner::Item | Owner::Trait { .. } => None,
        }
    }
}

/// The owner of `Owner::name`, as [`Ck::path_owner`] resolves it.
pub(crate) enum PathOwner {
    /// A name bound by a failed `use`: that error is the answer.
    Poison,
    /// A module member already reported missing.
    Missing,
    /// A module, whose member `name` is.
    Module(u32),
    /// A trait, with its written type arguments.
    Trait(DefId, Vec<Ty>),
    /// A type, a type parameter or a primitive.
    Type(Ty),
}

impl Ck<'_, '_> {
    /// Whether `e` is a bound method reference on a local, `local::name`,
    /// which a call checks against its parameter's type so that one passed
    /// for a bare `F < Fn(..)` parameter may hold a local reference to that
    /// local (`ref.generic.outlives.argument`).
    pub(crate) fn bound_local_ref(&self, e: NodeRef<'_>) -> bool {
        e.kind() == SyntaxKind::PathExpr
            && e.children().next().is_some_and(|base| {
                base.kind() == SyntaxKind::NameExpr && self.find_local(self.sym_of(base)).is_some()
            })
    }

    /// `Owner::name` or `value::name` as a value; `method_targs` are the
    /// member's written type arguments (`Counter::pick::[i32]`).
    /// What the owner of `Owner::name` names (`fn.ref.unbound`): a type, a
    /// trait, a type parameter or a module, as a qualified call's owner
    /// does; `None` when the base is a value (`fn.ref.bound`). A module
    /// member that is missing is reported here, as `Missing`. One lookup
    /// per path segment; `path_value` and `facts_of` share it, so both
    /// resolve an owner the same way.
    pub(crate) fn path_owner(&mut self, n: NodeRef<'_>) -> StageResult<Option<PathOwner>> {
        let [base] = n.parts();
        if !(matches!(base.kind(), SyntaxKind::NameExpr | SyntaxKind::TypeArgsExpr)
            && (base.kind() == SyntaxKind::TypeArgsExpr
                || self.find_local(self.sym_of(base)).is_none())
            || base.kind() == SyntaxKind::FieldExpr)
        {
            return Ok(None);
        }
        let (bnode, explicit) = if base.kind() == SyntaxKind::TypeArgsExpr {
            let [inner, tl] = base.parts();
            let gens = self.explicit_generics(inner);
            (inner, self.explicit_targs(inner, tl, &gens)?)
        } else {
            (base, vec![])
        };
        let text = self.cx.src.text(self.cx.src.first(bnode)).to_owned();
        let named = if bnode.kind() == SyntaxKind::FieldExpr {
            self.module_item(bnode)
        } else {
            if let Some(p) = self.type_param(&text) {
                return Ok(Some(PathOwner::Type(p)));
            }
            if let Some(p) = Prim::ALL.iter().find(|p| p.name() == text) {
                return Ok(Some(PathOwner::Type(Ty::prim(*p))));
            }
            self.scope_name(&text)
        };
        if let Some(Named::Item(def)) = named {
            self.note_use(def, &[], bnode);
        }
        Ok(match named {
            Some(Named::Poison) => Some(PathOwner::Poison),
            Some(Named::Missing) => Some(PathOwner::Missing),
            Some(Named::Module(m)) => Some(PathOwner::Module(m)),
            Some(Named::Item(def)) => match self.kind_of_item(def) {
                Some(HeadKind::Trait) => Some(PathOwner::Trait(def, explicit)),
                Some(HeadKind::Struct | HeadKind::Enum | HeadKind::Alias | HeadKind::Newtype) => {
                    Some(PathOwner::Type(self.ctor(def, &explicit, n)))
                }
                // A function's, and a name with no item kind, is a value.
                Some(HeadKind::Fn | HeadKind::Impl | HeadKind::Binding) | None => None,
            },
            None => None,
        })
    }

    pub(crate) fn path_value(
        &mut self,
        n: NodeRef<'_>,
        want: Option<Ty>,
        method_targs: &[Ty],
    ) -> StageResult<(Ref, Ty)> {
        let [base] = n.parts();
        let name = self.cx.src.text(self.cx.src.last(n)).to_owned();
        // `fn.ref.unbound`: the owner names a type, a trait or a type
        // parameter (the forms of a qualified call).
        match self.path_owner(n)? {
            Some(PathOwner::Poison) => return Ok(self.poison_value(n)),
            Some(PathOwner::Missing) => return Ok((Ref(NONE), Ty::POISON)),
            Some(PathOwner::Module(m)) => {
                let Some(def) = self.export(m, &name) else {
                    self.missing_export(m, &name, n);
                    return Ok((Ref(NONE), Ty::POISON));
                };
                if let Some(ItemData::Fn(sig, _)) = self.cx.lookup.item(def).map(|i| &i.data) {
                    let sig = sig.clone();
                    return self.item_value(def, &sig, method_targs, want, n);
                }
                return self.declaration_value(def, &name, want, n);
            }
            Some(PathOwner::Trait(def, explicit)) => {
                return self.trait_ref(def, explicit, &name, method_targs, want, n);
            }
            Some(PathOwner::Type(t)) => return self.type_ref(t, &name, method_targs, want, n),
            // The base is a value: its member is read below.
            None => {}
        }
        // `fn.ref.bound`: the base names a value. A `&self` or `&mut self`
        // method takes the address of a place now (`fn.ref.bound.address`).
        let base = self.bound_name(base)?;
        let (recv, rt) = match self.auto_address(base, &name)? {
            Receiver::Addressed(recv, rt, _) => {
                self.bound_receiver_kept(recv, base, n);
                return self.bound_ref(recv, rt, &name, method_targs, want, n);
            }
            Receiver::Value(recv, rt, _) => (recv, rt),
        };
        if let Some((recv, rt)) = self.pass_reference_receiver(recv, rt, &name, base)? {
            self.bound_receiver_kept(recv, base, n);
            return self.bound_ref(recv, rt, &name, method_targs, want, n);
        }
        self.bound_receiver_kept(recv, base, n);
        self.bound_ref(recv, rt, &name, method_targs, want, n)
    }

    /// A bound method reference `n` keeps its receiver, as a closure keeps
    /// what it captures, so a local reference receiver escapes
    /// (`ref.local.escape.fn-capture`) unless `n` is passed for a bare
    /// `F < Fn(..)` parameter (`ref.generic.outlives.argument`).
    fn bound_receiver_kept(&mut self, recv: Ref, base: NodeRef<'_>, n: NodeRef<'_>) {
        if recv.0 != NONE
            && self.local_capture_argument != Some(n.index())
            && self.ref_counted(self.b.ty_of(recv)) == Some(false)
        {
            let lo = self.cx.src.span(base).lo;
            self.spec.bound_escapes_mut().insert(lo);
            self.local_ref_escapes(base, crate::local_refs::Escape::Capture);
        }
    }

    /// A function item as a value (`fn.type.generic.*`).
    pub(crate) fn item_value(
        &mut self,
        def: DefId,
        sig: &FnSig,
        explicit: &[Ty],
        want: Option<Ty>,
        n: NodeRef<'_>,
    ) -> StageResult<(Ref, Ty)> {
        self.note_use(def, &[], n);
        if def == self.cx.names.known.dbg {
            self.note_dbg(n, false);
        }
        // A registration function is never a value (`module.testing.direct-call`).
        if self.is_registration_fn(def) {
            let name = self
                .cx
                .lookup
                .item(def)
                .map_or_default(|i| self.cx.names.text(i.name).to_owned());
            let msg = format!("`{name}` is called only as a test registration in test position");
            self.err(Code::MisplacedTestCase, n, &msg);
            return Ok((Ref(NONE), Ty::POISON));
        }
        // `facts_of` is only the callee of a direct call (`annot.facts-of.target.error`).
        if self
            .cx
            .lookup
            .item(def)
            .and_then(hd_resolve::Item::intrinsic)
            .is_some_and(|k| self.cx.names.text(k) == "facts_of")
        {
            return Ok(self.bad_facts_target(n, "it is called, not used as a value"));
        }
        // `join` is only the callee of a direct call (`req.combinator.all-direct`).
        if self
            .cx
            .lookup
            .item(def)
            .and_then(hd_resolve::Item::intrinsic)
            .is_some_and(|k| self.cx.names.text(k) == "task_all")
        {
            self.err(
                Code::TypeMismatch,
                n,
                "`join` is only the callee of a direct call, not a function value",
            );
            return Ok((Ref(NONE), Ty::POISON));
        }
        let sig = self.with_result(def, sig.clone());
        let vars = self.fresh_generics(&sig, explicit, n)?;
        let m = Member {
            def,
            sig,
            vars,
            owner: Owner::Item,
        };
        self.unbound(m, want, n)
    }

    /// `Type::name`, `T::name`: an unbound reference through the lookup
    /// of a qualified call (`fn.ref.lookup`).
    fn type_ref(
        &mut self,
        t: Ty,
        name: &str,
        explicit: &[Ty],
        want: Option<Ty>,
        n: NodeRef<'_>,
    ) -> StageResult<(Ref, Ty)> {
        match self.member_of(t, name, explicit, n)? {
            Some(m) => {
                self.note_use(m.def, &[], n);
                self.unbound(m, want, n)
            }
            None => Ok((Ref(NONE), Ty::POISON)),
        }
    }

    /// The method `name` that trait `tr` declares, with the trait's
    /// generic count, or `unknown-method` at `n` (`trait.qualified.declaring`).
    /// The caller resolved `tr` as a trait.
    pub(crate) fn trait_method(
        &mut self,
        tr: DefId,
        name: &str,
        n: NodeRef<'_>,
    ) -> Option<(usize, DefId)> {
        let sym = self.cx.names.syms.intern(name);
        let (n_trait, found) = match self.cx.lookup.item(tr) {
            Some(
                item @ hd_resolve::Item {
                    data: ItemData::Trait(td),
                    ..
                },
            ) => (
                item.generics.len(),
                td.methods.iter().find(|(s, _)| *s == sym),
            ),
            _ => (0, None),
        };
        let Some(&(_, method)) = found else {
            let msg = format!(
                "no method `{name}` on trait {}",
                self.cx.names.display_name(tr)
            );
            self.err(Code::UnknownMethod, n, &msg);
            return None;
        };
        Some((n_trait, method))
    }

    /// `Trait::name`: `Self` comes from the expected type or the call
    /// (`fn.ref.trait-self`); only the trait's own members
    /// (`trait.qualified.declaring`).
    fn trait_ref(
        &mut self,
        tr: DefId,
        mut trait_args: Vec<Ty>,
        name: &str,
        explicit: &[Ty],
        want: Option<Ty>,
        n: NodeRef<'_>,
    ) -> StageResult<(Ref, Ty)> {
        let pool = self.pool();
        let Some((n_trait, method)) = self.trait_method(tr, name, n) else {
            return Ok((Ref(NONE), Ty::POISON));
        };
        self.note_use(method, &[], n);
        while trait_args.len() < n_trait {
            trait_args.push(self.infer.fresh(pool, VarKind::General));
        }
        let self_ty = match self.template_self(tr) {
            Some(t) => t,
            None => self.infer.fresh(pool, VarKind::General),
        };
        let Some(sig) = self.sig_of(method) else {
            return Ok(self.poison_value(n));
        };
        let vars = self.fresh_generics(&sig, explicit, n)?;
        let m = Member {
            def: method,
            sig,
            vars,
            owner: Owner::Trait {
                def: tr,
                self_ty,
                args: trait_args,
                choice: None,
            },
        };
        if m.sig.receiver
            && let Some(want) = want
            && let TyData::Fn { params, .. } = pool.get(self.resolved(want))
            && let Some(&receiver) = pool.list_items(params).first()
            && let Some((tv, writable)) = self.dyn_ref_of(receiver)
            && let TyData::TraitValue {
                def: from,
                args: from_args,
                ..
            } = pool.get(tv)
            && let Some(inherited) =
                supertrait_args(self.cx.lookup, pool, (from, from_args), None, tr)
        {
            let mut m = m;
            if let Owner::Trait {
                self_ty,
                args,
                choice,
                ..
            } = &mut m.owner
            {
                *self_ty = tv;
                for (arg, actual) in args.iter().zip(pool.list_items(inherited)) {
                    self.expect_ty(
                        *actual,
                        *arg,
                        n,
                        "trait argument",
                        crate::body::ExpectPosition::General,
                    );
                }
                *choice = Some((ChoiceKind::TraitValue, tr.raw()));
            }
            return self.dynamic_member_ref(m, (receiver, tv, writable), None, Some(want), n);
        }
        self.unbound(m, want, n)
    }

    /// The member `name` of `t` as a method call would find it, or
    /// `None` after reporting why there is none.
    fn member_of(
        &mut self,
        t: Ty,
        name: &str,
        explicit: &[Ty],
        n: NodeRef<'_>,
    ) -> StageResult<Option<Member>> {
        let pool = self.pool();
        let t = self.norm_ty(t);
        if matches!(self.resolved(t), Ty::NEVER | Ty::POISON) {
            return Ok(None);
        }
        let trait_member = |ck: &mut Self, trait_: DefId, method: DefId, mut args: Vec<Ty>| {
            let n_trait = ck.cx.lookup.item(trait_).map_or(0, |i| i.generics.len());
            while args.len() < n_trait {
                args.push(ck.infer.fresh(pool, VarKind::General));
            }
            (ck.resolved(t), args, method)
        };
        let m = match self.resolve_method(t, name)? {
            Some(Hit::Inherent {
                method,
                impl_def,
                impl_args,
            }) => {
                let Some(sig) = self.sig_of(method) else {
                    return Ok(None);
                };
                let vars = self.fresh_generics(&sig, explicit, n)?;
                Member {
                    def: method,
                    sig,
                    vars,
                    owner: Owner::Impl {
                        def: impl_def,
                        args: impl_args,
                    },
                }
            }
            Some(Hit::Trait {
                trait_,
                method,
                args,
                choice,
            }) => {
                let (self_ty, args, method) = trait_member(self, trait_, method, args);
                let Some(sig) = self.sig_of(method) else {
                    return Ok(None);
                };
                let vars = self.fresh_generics(&sig, explicit, n)?;
                Member {
                    def: method,
                    sig,
                    vars,
                    owner: Owner::Trait {
                        def: trait_,
                        self_ty,
                        args,
                        choice: Some(choice),
                    },
                }
            }
            // One trait with several instantiations: its arguments come
            // from the expected type, and the bound check picks the impl.
            // A method whose impl waits for inference: the same, the
            // bound check leaving its goal pending.
            Some(Hit::Choice { trait_, method, .. } | Hit::Pending { trait_, method }) => {
                let (self_ty, args, method) = trait_member(self, trait_, method, vec![]);
                let Some(sig) = self.sig_of(method) else {
                    return Ok(None);
                };
                let vars = self.fresh_generics(&sig, explicit, n)?;
                Member {
                    def: method,
                    sig,
                    vars,
                    owner: Owner::Trait {
                        def: trait_,
                        self_ty,
                        args,
                        choice: None,
                    },
                }
            }
            Some(Hit::UnknownReceiver(on)) => {
                self.unknown_method_receiver(&on, name, n);
                return Ok(None);
            }
            Some(Hit::TooDeep(traits)) => {
                self.method_too_deep(name, &traits, n);
                return Ok(None);
            }
            Some(Hit::Ambiguous(traits)) => {
                let names: Vec<String> = self
                    .cx
                    .names
                    .display_names(&traits)
                    .iter()
                    .map(|d| format!("`{d}`"))
                    .collect();
                let msg = format!(
                    "`{name}` on {} is ambiguous: the traits {} each supply it; write `Trait::{name}`",
                    self.show(t),
                    names.join(" and ")
                );
                self.err(Code::AmbiguousMethod, n, &msg);
                return Ok(None);
            }
            None => {
                // `fn.ref.no-fields`: `::` never names a field.
                let msg = if self.field_of(t, name).is_some() {
                    format!(
                        "`{name}` is a field of {}; `::` names only methods and associated functions, so write a closure",
                        self.show(t)
                    )
                } else if self.variant_fields(t, name).is_some() {
                    // Nor a variant: a variant is `Enum.Variant`, or
                    // `.Variant` where the type is known.
                    format!(
                        "`{name}` is a variant of {0}; `::` names only methods and associated functions, so write `{0}.{name}`",
                        self.show(t)
                    )
                } else {
                    format!("no method `{name}` on {}", self.show(t))
                };
                self.no_method(t, name, (n, None), &msg);
                return Ok(None);
            }
        };
        Ok(Some(m))
    }

    /// Whether `t` has a member `name` that `T::name` reaches, by the
    /// lookup of `type_ref`; when it has none, `member_of` has reported
    /// why at `n`, as a function reference would.
    pub(crate) fn has_member(&mut self, t: Ty, name: &str, n: NodeRef<'_>) -> StageResult<bool> {
        Ok(self.member_of(t, name, &[], n)?.is_some())
    }

    /// The member's function type without its first `skip` parameters.
    /// The signature type of the module-level function `def` in its own
    /// generic scope, with its `!` and requirement row: the type a typed
    /// fact on it checks against (`annot.typed-fact.declared-type`).
    pub(crate) fn own_fn_ty(&mut self, def: DefId) -> StageResult<Ty> {
        let Some(sig) = self.sig_of(def) else {
            return Ok(Ty::POISON);
        };
        let m = Member {
            def,
            sig,
            vars: Vec::new(),
            owner: Owner::Item,
        };
        Ok(self.member_fn_ty(&m, 0)?.ty)
    }

    pub(crate) fn member_fn_ty(&mut self, m: &Member, skip: usize) -> StageResult<MemberFnType> {
        let pool = self.pool();
        // A function value carries its row: an open read of it while its
        // recursive group is being checked.
        let row = if let Some(row) = crate::results::row_now(self.cx, m.def, m.sig.row) {
            row
        } else {
            let mut args = vec![(m.def, m.vars.clone())];
            args.extend(m.impl_owner().map(|(d, a)| (d, a.to_vec())));
            let param = self.open_read(m.def, args, Vec::new());
            pool.row(&hd_types::RowData {
                keys: Vec::new(),
                params: vec![param],
            })
        };
        let mut params = Vec::with_capacity(m.sig.params.len());
        for p in m.sig.params.iter().skip(skip) {
            params.push(self.normalize_deep(m.inst(pool, p.1))?);
        }
        let result = self.normalize_deep(m.inst(pool, m.sig.ret))?;
        // A `List` vararg stays a rest element of the inputs
        // (`fn.type.vararg-rest`); a tuple vararg is an ordinary input.
        let list = self.cx.names.known.list;
        let rest = m.sig.variadic
            && params.len() + skip == m.sig.params.len()
            && params.last().is_some_and(
                |t| matches!(pool.get(*t), TyData::Adt(AdtId::Declared(def), _) if def == list),
            );
        let params = pool.list(&params);
        let row = m.inst_row(pool, row);
        let suspends = m.sig.suspends;
        let inputs = if rest { Inputs::Rest } else { Inputs::Fixed };
        let ty = pool
            .fn_ty(params, result, row)
            .suspends(suspends)
            .inputs(inputs)
            .deps(self.sig_fn_deps(&m.sig, skip))
            .intern();
        Ok(MemberFnType {
            ty,
            params,
            result,
            row,
            suspends,
            inputs,
        })
    }

    /// Solves what the expected function type determines
    /// (`fn.type.generic.instantiate-from`): each parameter and the
    /// result, one at a time. A part that does not unify is left to the
    /// coercion at the use, which reports it or adapts the value.
    pub(crate) fn fit_expected(&mut self, ft: Ty, want: Option<Ty>) {
        let Some(w) = want else {
            return;
        };
        let pool = self.pool();
        let w = self.resolved(w);
        let (
            TyData::Fn {
                params: wp,
                result: wr,
                inputs: wi,
                ..
            },
            TyData::Fn {
                params: fp,
                result: fr,
                inputs: fi,
                ..
            },
        ) = (pool.get(w), pool.get(ft))
        else {
            return;
        };
        // An inputs tuple of unknown arity is solved whole
        // (`fn.type.ctor.inputs`).
        let (wp, fp) = if wi != fi && (wi == Inputs::Tuple || fi == Inputs::Tuple) {
            (
                vec![pool.inputs_tuple(wp, wi)],
                vec![pool.inputs_tuple(fp, fi)],
            )
        } else {
            (pool.list_items(wp).to_vec(), pool.list_items(fp).to_vec())
        };
        if wp.len() != fp.len() {
            return;
        }
        for (a, b) in fp.into_iter().zip(wp).chain([(fr, wr)]) {
            self.unify_now(a, b);
        }
    }

    /// The member's bounds, and for a trait member whose impl is not
    /// chosen yet, the trait itself; a bound on a type not known yet
    /// waits for the end of the body.
    fn member_bounds(&mut self, m: &mut Member, n: NodeRef<'_>) -> StageResult<()> {
        let pool = self.pool();
        if let Owner::Trait {
            def,
            self_ty,
            args,
            choice: choice @ None,
        } = &mut m.owner
        {
            let tref = TraitRef {
                trait_: *def,
                self_ty: self.infer.resolve(pool, *self_ty),
                args: pool.list(args),
            };
            *choice = Some(self.call_choice(tref, m.def, n, None)?);
        }
        let m = &*m;
        if let Owner::Impl { def, args } = &m.owner {
            self.impl_bounds_of(*def, args, n)?;
        }
        let inst = |x: Ty| m.inst(pool, x);
        self.bounds_of(m.def, &m.sig, &m.vars, (&inst, &[]), n)
    }

    /// Records the reference's type variables, decided at the end of the
    /// statement (`fn.type.generic.default`, `fn.type.generic.unsolved`).
    fn open_ref_params(&mut self, m: &Member, n: NodeRef<'_>) {
        let pool = self.pool();
        let empty_row = pool.intern_ty(&TyData::Row(RowId::EMPTY));
        match &m.owner {
            Owner::Item => {}
            Owner::Impl { args, .. } => {
                for a in args {
                    self.spec.ref_params_mut().push((*a, None, n.index()));
                }
            }
            Owner::Trait { self_ty, args, .. } => {
                self.spec.ref_params_mut().push((*self_ty, None, n.index()));
                for a in args {
                    self.spec.ref_params_mut().push((*a, None, n.index()));
                }
            }
        }
        for (i, g) in m.sig.generics.iter().enumerate() {
            let default = if g.row {
                Some(empty_row)
            } else {
                g.default.map(|d| m.inst(pool, d))
            };
            self.spec
                .ref_params_mut()
                .push((m.vars[i], default, n.index()));
        }
    }

    /// Steps 7 to 9 of a reference's instantiation for the variables
    /// recorded since `start`: an unsolved one takes its default, else it
    /// is `cannot-infer-type` (once per reference) and stands for poison.
    /// A use that already has an error inside it, such as a rejected
    /// argument or a mismatch with its expected type, gets no second error.
    pub(crate) fn close_ref_params(&mut self, start: usize) {
        if self.spec.ref_params.len() <= start {
            return;
        }
        let pool = self.pool();
        let open = self.spec.ref_params_mut().split_off(start);
        for (v, d, _) in &open {
            if let Some(d) = d
                && self.unsolved(*v)
            {
                let _ = self.infer.unify(pool, *v, *d);
            }
        }
        self.close_unsolved(open.into_iter().map(|(v, _, at)| (v, at)).collect());
    }

    /// Closes the variables of the call parameters recorded since
    /// `start`, once the body's waiting impls are settled.
    pub(crate) fn close_call_params(&mut self, start: usize) {
        if self.spec.call_params.len() > start {
            let open = self.spec.call_params_mut().split_off(start);
            self.close_unsolved(open);
        }
    }

    /// An unsolved variable is `cannot-infer-type` (once per use) and
    /// then stands for poison.
    fn close_unsolved(&mut self, open: Vec<(Ty, crate::body::NodeRefIdx)>) {
        let pool = self.pool();
        let mut reported = None;
        for (v, at) in open {
            if !self.unsolved(v) {
                continue;
            }
            // A parameter only `never` arguments met is decided at the
            // end of the body (`types.lct.never.all`).
            let root = self.infer.shallow(pool, v);
            if self
                .spec
                .never_args
                .iter()
                .any(|&w| self.infer.shallow(pool, w) == root)
            {
                continue;
            }
            if reported != Some(at) {
                reported = Some(at);
                let node = self.cx.src.parse.tree.node(at);
                let span = self.cx.src.span(node);
                let failed = (0..self.diags.len()).any(|i| {
                    let at = self.diags.primary[i];
                    self.diags.severity[i] == Severity::Error
                        && at.file == span.file
                        && span.lo <= at.lo
                        && at.hi <= span.hi
                });
                if !failed {
                    self.err(
                        Code::CannotInferType,
                        node,
                        "a type argument here has no solution; write it explicitly or give an expected type",
                    );
                }
            }
            self.infer
                .rebind(pool, self.infer.shallow(pool, v), Ty::POISON);
        }
    }

    /// A trait-qualified associated call's `Self` that inference never
    /// determined (`trait.assoc-call.trait.undetermined`): an error naming
    /// the qualified forms, once per call, and then poison, as for
    /// unsolved call parameters.
    pub(crate) fn close_assoc_self(&mut self) {
        let open = self.spec.assoc_self_mut().take();
        let pool = self.pool();
        for (v, at) in open {
            if !self.unsolved(v) {
                continue;
            }
            let node = self.cx.src.parse.tree.node(at);
            let span = self.cx.src.span(node);
            let failed = (0..self.diags.len()).any(|i| {
                let cover = self.diags.primary[i];
                self.diags.severity[i] == Severity::Error
                    && cover.file == span.file
                    && span.lo <= cover.lo
                    && cover.hi <= span.hi
            });
            if !failed {
                self.err(
                    Code::CannotInferType,
                    node,
                    "this call leaves `Self` undetermined; write `Type::f(args)` or `T::f(args)` instead",
                );
            }
            self.infer
                .rebind(pool, self.infer.shallow(pool, v), Ty::POISON);
        }
    }

    /// `fn.crossing.no-value`: a function with a crossing parameter is only
    /// called, so every closure it gets is checked at a call. Reported here.
    fn crossing_value(&mut self, m: &Member, n: NodeRef<'_>) -> bool {
        if m.sig.crossing.is_empty() {
            return false;
        }
        self.err(
            Code::CrossingClosureNotLiteral,
            n,
            "a function with a crossing parameter is only called, never a value: a value's caller could pass any closure",
        );
        true
    }

    /// The rest of an unbound reference: fit, bounds, `ItemRef`.
    fn unbound(
        &mut self,
        mut m: Member,
        want: Option<Ty>,
        n: NodeRef<'_>,
    ) -> StageResult<(Ref, Ty)> {
        if self.crossing_value(&m, n) {
            return Ok(self.poison_value(n));
        }
        let pool = self.pool();
        self.note_call(m.def);
        let function = self.member_fn_ty(&m, 0)?;
        let ft = function.ty;
        self.fit_expected(ft, want);
        self.member_bounds(&mut m, n)?;
        self.open_ref_params(&m, n);
        let targs = m.owner_args(true);
        if self.lowers_call(m.def) || self.tracked_caller(m.def).is_some() {
            return Ok((
                self.lowered_ref(&m, (function.params, function.result), ft, n),
                ft,
            ));
        }
        // A call-site record names the function (`module.dbg.value.function`).
        let span = self.cx.src.span(n);
        self.spec.named_fns_mut().insert((span.lo, span.hi), m.def);
        let a = self.b.refs_record(&[Ref(m.def.raw())]);
        let l = pool.list(&targs);
        let bw = self.b.refs_record(&[Ref(l.0)]);
        Ok((self.b.emit(Tag::ItemRef, a, bw, ft, n.index()), ft))
    }

    /// The callee a reference to member `m` calls, at its owner's
    /// arguments and its own.
    pub(crate) fn member_callee(&mut self, m: &Member) -> Callee {
        let pool = self.pool();
        let targs = pool.list(&m.owner_args(false));
        match &m.owner {
            Owner::Item | Owner::Impl { .. } => Callee::Item { def: m.def, targs },
            Owner::Trait {
                def,
                self_ty,
                choice,
                ..
            } => Callee::TraitMethod {
                trait_: *def,
                method: m.def,
                self_ty: self.infer.resolve(pool, *self_ty),
                targs,
                choice: choice.unwrap_or((ChoiceKind::Builtin, 0)),
            },
        }
    }

    /// A reference to a member whose call checking lowers itself
    /// (`Ck::lowered_call`: `box`, `identity_of`,
    /// `Ptr.read`, `Ptr.write`, `Fn.call`, `FnMut.call_mut`, and the `List`
    /// and `Map` intrinsics such as `push`): a closure of type `ft`
    /// (`params` to `result`) whose body is that lowered call of its
    /// parameters. Such a member has no body a later stage could call, so
    /// an `ItemRef` of it would have no target.
    /// Cost: one closure body of one call, per reference.
    fn lowered_ref(
        &mut self,
        m: &Member,
        (params, result): (hd_types::TyList, Ty),
        ft: Ty,
        n: NodeRef<'_>,
    ) -> Ref {
        let pool = self.pool();
        let syn = n.index();
        let ptys = pool.list_items(params).to_vec();
        let locals: Vec<_> = ptys
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let s = self.cx.names.syms.intern(&format!("${i}"));
                self.b.local(*t, s, local_flags::PARAM, syn)
            })
            .collect();
        let callee = self.member_callee(m);
        let mark = self.b.open_sub(&locals);
        let blk = self.b.open_block();
        let refs: Vec<Ref> = locals
            .iter()
            .zip(&ptys)
            .map(|(l, t)| self.b.get(*l, ReadMode::Use, *t, syn))
            .collect();
        // A new object `box` makes belongs to this closure's body.
        self.scopes.push(hd_base::HashMap::default());
        let r = if self.tracked_caller(m.def).is_some() {
            // `fn.caller.value`: the call binds the place that creates the
            // value.
            let saved = std::mem::replace(&mut self.site_value, true);
            let (r, _) = self.emit_call(&callee, &refs, result, false, false, n);
            self.site_value = saved;
            r
        } else {
            match self.lowered_call(&callee, &refs, result, false, n) {
                Some((r, _)) => r,
                None => self.b.call(&callee, &refs, Providers::None, result, syn),
            }
        };
        self.scopes.pop();
        let root = self.b.close_block(blk, Some(r), result, syn);
        self.b.close_sub(mark, root, ft, syn)
    }

    /// A method reference through a trait value reference. Keep the written
    /// receiver type at the closure boundary, then read its payload for the
    /// same vtable call as a direct method call. A bound reference captures
    /// that reference once, preserving its place and permission.
    pub(crate) fn dynamic_member_ref(
        &mut self,
        mut m: Member,
        (receiver, tv, writable): (Ty, Ty, bool),
        bound: Option<Ref>,
        want: Option<Ty>,
        n: NodeRef<'_>,
    ) -> StageResult<(Ref, Ty)> {
        if self.crossing_value(&m, n) {
            return Ok(self.poison_value(n));
        }
        let pool = self.pool();
        let (trait_, _, _) = m.owner.trait_parts()?;
        let name = self
            .cx
            .lookup
            .item(m.def)
            .map_or("method", |item| self.cx.names.text(item.name));
        if let Some(message) = super::call::dyn_unavailable(pool, name, &m.sig, m.sig.ret) {
            self.err(Code::DynMemberUnavailable, n, &message);
            return Ok(self.poison_value(n));
        }
        let changes = self.changes_receiver(&m.sig);
        if changes && !writable {
            let message = format!(
                "`{name}` changes its receiver, but this method reference has a read-only `&dyn` receiver; use `&mut dyn`"
            );
            self.err(Code::NotWritable, n, &message);
            return Ok(self.poison_value(n));
        }
        let unavailable = !m.sig.receiver
            || m.sig
                .params
                .iter()
                .skip(1)
                .map(|(_, t)| *t)
                .chain([m.sig.ret])
                .chain(m.sig.generics.iter().flat_map(|g| g.bounds.iter().copied()))
                .any(|t| pool.names_trait_self(t, trait_))
            || pool.row_names_trait_self(m.sig.row, trait_);
        if unavailable {
            self.err(Code::DynMemberUnavailable, n, "this member cannot be referenced through a trait value: it has no receiver or names `Self` outside it");
            return Ok(self.poison_value(n));
        }
        let MemberFnType {
            params,
            result,
            row,
            suspends,
            inputs,
            ..
        } = self.member_fn_ty(&m, 1)?;
        let mut ptys = Vec::new();
        if bound.is_none() {
            ptys.push(receiver);
        }
        ptys.extend(pool.list_items(params));
        let ft = pool
            .fn_ty(pool.list(&ptys), result, row)
            .suspends(suspends)
            .inputs(inputs)
            .deps(self.sig_fn_deps(&m.sig, usize::from(bound.is_some())))
            .intern();
        self.fit_expected(ft, want);
        self.member_bounds(&mut m, n)?;
        self.open_ref_params(&m, n);
        self.note_call(m.def);
        let syn = n.index();
        let captured = bound.map(|r| {
            let name = self.cx.names.syms.intern("$receiver");
            let local = self.b.local(receiver, name, local_flags::ASSIGNED, syn);
            self.set_local(local, r, syn);
            local
        });
        let locals: Vec<_> = ptys
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let name = self.cx.names.syms.intern(&format!("${i}"));
                self.b.local(*t, name, local_flags::PARAM, syn)
            })
            .collect();
        let mark = self.b.open_sub(&locals);
        if let Some(local) = captured {
            self.b.capture(mark, local);
            self.add_flags(local, local_flags::READ | local_flags::CAPTURED);
        }
        let blk = self.b.open_block();
        let recv = self.b.get(
            captured.unwrap_or_else(|| locals[0]),
            ReadMode::Use,
            receiver,
            syn,
        );
        let (payload, _) = self.emit_deref(recv, receiver, syn);
        let mut refs = vec![payload];
        for (local, ty) in locals.iter().zip(&ptys).skip(usize::from(bound.is_none())) {
            refs.push(self.b.get(*local, ReadMode::Use, *ty, syn));
        }
        let (_, args, choice) = m.owner.trait_parts()?;
        let mut all = args.to_vec();
        all.extend(&m.vars);
        let callee = Callee::TraitMethod {
            trait_,
            method: m.def,
            self_ty: tv,
            targs: pool.list(&all),
            choice: choice.unwrap_or((ChoiceKind::TraitValue, trait_.raw())),
        };
        let r = self.b.call(&callee, &refs, Providers::None, result, syn);
        if suspends {
            self.b.body_mut().tags[r.0 as usize] = Tag::Await;
        }
        let root = self.b.close_block(blk, Some(r), result, syn);
        Ok((self.b.close_sub(mark, root, ft, syn), ft))
    }

    /// `value::name`: the receiver is evaluated once, into a local the
    /// closure captures (`fn.ref.bound.capture`); calling the closure
    /// calls the method on it (`fn.ref.bound.type`).
    fn bound_ref(
        &mut self,
        recv: Ref,
        rt: Ty,
        name: &str,
        explicit: &[Ty],
        want: Option<Ty>,
        n: NodeRef<'_>,
    ) -> StageResult<(Ref, Ty)> {
        let pool = self.pool();
        let rt = self.norm_ty(rt);
        let dynamic = self.dyn_ref_of(rt);
        let lookup = dynamic.map_or(rt, |(tv, _)| tv);
        let Some(mut m) = self.member_of(lookup, name, explicit, n)? else {
            return Ok((Ref(NONE), Ty::POISON));
        };
        self.note_use(m.def, &[], n);
        // `fn.ref.bound.associated`.
        if !m.sig.receiver {
            let msg = format!(
                "`{name}` is an associated function; a bound reference names a method, so write `{}::{name}`",
                self.show(self.resolved(rt))
            );
            self.err(Code::UnknownMethod, n, &msg);
            return Ok((Ref(NONE), Ty::POISON));
        }
        if self.crossing_value(&m, n) {
            return Ok(self.poison_value(n));
        }
        if let Some((tv, writable)) = dynamic
            && matches!(
                m.owner,
                Owner::Trait {
                    choice: Some((ChoiceKind::TraitValue, _)),
                    ..
                }
            )
        {
            return self.dynamic_member_ref(m, (rt, tv, writable), Some(recv), want, n);
        }
        self.note_call(m.def);
        // `fn.ref.bound.address.writable`.
        let addressed = self.addressed(recv, rt);
        let by_ref = self.ref_receiver_kind(m.def);
        let recv = match by_ref {
            Some(kind) if !addressed => self.fit_receiver(recv, rt, kind, name, n),
            _ => recv,
        };
        let function = self.member_fn_ty(&m, 1)?;
        let ft = function.ty;
        self.fit_expected(ft, want);
        self.member_bounds(&mut m, n)?;
        self.open_ref_params(&m, n);
        let MemberFnType {
            params,
            result,
            suspends,
            ..
        } = function;
        let callee = self.member_callee(&m);
        let syn = n.index();
        let receiver = self.cx.names.syms.intern("$receiver");
        // A reference receiver is captured as the reference.
        let rt = if by_ref.is_some() && recv.0 != NONE {
            self.b.ty_of(recv)
        } else {
            rt
        };
        let rl = self.b.local(rt, receiver, local_flags::ASSIGNED, syn);
        self.set_local(rl, recv, syn);
        // `fn.trait.read-only.bound-ref`: a `&mut self` method changes its
        // receiver, so the reference implements only `FnMut`.
        if by_ref == Some((true, false)) {
            self.spec.closure_writes_mut().insert(syn, rl);
        }
        let ptys = pool.list_items(params).to_vec();
        let locals: Vec<_> = ptys
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let s = self.cx.names.syms.intern(&format!("${i}"));
                self.b.local(*t, s, local_flags::PARAM, syn)
            })
            .collect();
        let mark = self.b.open_sub(&locals);
        self.b.capture(mark, rl);
        self.add_flags(rl, local_flags::READ | local_flags::CAPTURED);
        let blk = self.b.open_block();
        let mut refs = vec![self.b.get(rl, ReadMode::Use, rt, syn)];
        for (l, t) in locals.iter().zip(&ptys) {
            refs.push(self.b.get(*l, ReadMode::Use, *t, syn));
        }
        let r = match self.lowered_call(&callee, &refs, result, false, n) {
            Some((r, _)) => r,
            None => self.b.call(&callee, &refs, Providers::None, result, syn),
        };
        if suspends {
            self.b.body_mut().tags[r.0 as usize] = Tag::Await;
        }
        let root = self.b.close_block(blk, Some(r), result, syn);
        Ok((self.b.close_sub(mark, root, ft, syn), ft))
    }
}
