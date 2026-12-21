//! Reference receivers (spec 07 "Methods And Receivers"): a method declared
//! `&self` takes `&Self`, one declared `&mut self` takes `&mut Self`, and a
//! call of one on a place takes the place's address, as Go does:
//! `p.translate(d)` means `(&mut p).translate(d)` (`fn.method.auto-address`).
//! A call on a place needs it writable for `&mut self`; either reference
//! receiver on a temporary refers to a new object holding its value.
//!
//! The address is a reference value (`crates/hd_wasm/DESIGN.md`
//! §15.2, "References"), built by `refs.rs`.

use hd_base::{DefId, NodeIdx, StageResult};
use hd_diag::{Code, FixSafety};
use hd_syntax::{NodeRef, SyntaxKind, TokenKind};
use hd_tir::ir::{ChoiceKind, NONE, Ref, Tag, local_flags};
use hd_types::{Ty, TyData};

use crate::body::Ck;
use crate::call::{FailedInherent, Hit};
use crate::refs::{Operand, Place, Root};
use crate::trial::Settle;
use crate::writable::Use;

/// A call's error-only lookup result. Ordinary successful lookup keeps
/// its existing receiver/call path (`Unlooked`); `Absent` records that the
/// failed-candidate probe found none, and `Failed` carries its one pick.
/// `OwnValue` retains a viable reference method so call checking does not
/// look it up again. The only allocation is a failed call's witness.
pub(crate) enum ReceiverPick {
    Unlooked,
    Absent(Ty),
    Failed(Box<FailedInherent>),
    /// A viable by-value method of a reference, before its failed referent.
    OwnValue(Hit),
}

/// How a method call or a bound method reference takes its receiver
/// ([`Ck::auto_address`]).
pub(crate) enum Receiver {
    /// A reference: the address of a place-shaped receiver
    /// (`fn.method.auto-address`), or a receiver that already is a
    /// reference, with the type of the value it refers to.
    Addressed(Ref, Ty, ReceiverPick),
    /// The receiver's own value, checked as an expression.
    Value(Ref, Ty, ReceiverPick),
}

impl Ck<'_, '_> {
    /// Whether the method `method` takes a reference receiver, as
    /// `(mutable, counted)`: whether it is `&mut`, and whether it is
    /// counted, `*self` or `*mut self`.
    pub(crate) fn ref_receiver_kind(&self, method: DefId) -> Option<(bool, bool)> {
        let pool = self.pool();
        let sig = self.declared_sig(method)?;
        let &(_, st) = sig.params.first()?;
        if !sig.receiver {
            return None;
        }
        if let TyData::Ref {
            mutable, counted, ..
        } = pool.get(st)
        {
            return Some((mutable, counted));
        }
        None
    }

    /// Whether the method `name` on `t` takes a counted receiver, `*self`
    /// or `*mut self` (`fn.method.counted-self`).
    fn counted_receiver_named(&mut self, t: Ty, name: &str) -> StageResult<bool> {
        let t = self.norm_ty(t);
        if matches!(self.resolved(t), Ty::NEVER | Ty::POISON) {
            return Ok(false);
        }
        let method = match self.resolve_method(t, name)? {
            Some(Hit::Inherent { method, .. }) => method,
            Some(Hit::Trait { choice, .. }) if choice.0 == ChoiceKind::TraitValue => {
                return Ok(false);
            }
            Some(
                Hit::Trait { method, .. }
                | Hit::Choice { method, .. }
                | Hit::Pending { method, .. },
            ) => method,
            _ => return Ok(false),
        };
        Ok(self
            .ref_receiver_kind(method)
            .is_some_and(|(_, counted)| counted))
    }

    /// The receiver a member of `base` reads. A binding expression
    /// `(name := e)` evaluates to its initializer's value, which its name
    /// now holds (`expr.bind.one-name`): it is checked here, as a
    /// statement, and its name is the receiver, a place. So a `&self`
    /// method borrows the bound value and a `self` method moves it
    /// (`ref.move.sites`), as on any local; reading it as a temporary
    /// would copy a value that may not be copied. Any other `base` is
    /// returned as it is.
    pub(crate) fn bound_name<'t>(&mut self, base: NodeRef<'t>) -> StageResult<NodeRef<'t>> {
        let mut e = base;
        while e.kind() == SyntaxKind::ParenExpr {
            let [inner] = e.parts();
            e = inner;
        }
        match e.children().next() {
            Some(pat)
                if e.kind() == SyntaxKind::BindingExpr
                    && pat.kind() == SyntaxKind::BindingPattern =>
            {
                self.expr(e, Some(Ty::VOID))?;
                Ok(pat)
            }
            _ => Ok(base),
        }
    }

    /// The type a place-shaped receiver expression would read, without
    /// evaluating it: a local or top-level binding, a field of one, or a
    /// value read through a reference (`*r`). `None` for any other
    /// expression.
    pub(crate) fn peek_place_ty(&self, e: NodeRef<'_>) -> Option<Ty> {
        let kids = e.kids();
        match e.kind() {
            SyntaxKind::ParenExpr => match kids.as_slice() {
                [inner] => self.peek_place_ty(*inner),
                _ => None,
            },
            // A binding's name, after `bound_name` checked it.
            SyntaxKind::NameExpr | SyntaxKind::BindingPattern => {
                let s = self.sym_of(e);
                if let Some((l, _)) = self.find_local(s) {
                    return (!self.spec.local_generics.contains_key(&l))
                        .then(|| self.b.local_ty(l));
                }
                self.global_binding(s).map(|g| g.ty)
            }
            SyntaxKind::FieldExpr => {
                // `Enum.Variant.shared` names its variant's shared data, a
                // read-only place (`expr.place.enum-shared-field`).
                if let Some(t) = self.peek_shared_of_variant(e) {
                    return Some(t);
                }
                // `ref.read.auto`: through every reference level.
                let mut base = self.peek_place_ty(*kids.first()?)?;
                while let Some((inner, _)) = self.ref_of(base) {
                    base = self.deref_ty(inner);
                }
                let name = self.cx.src.text(self.cx.src.last(e));
                // A shared enum field is a read-only place
                // (`expr.place.enum-shared-field`).
                self.field_of(base, name)
                    .or_else(|| self.tuple_elem_of(base, name))
                    .map(|(_, t)| t)
                    .or_else(|| self.shared_param(base, name).map(|(_, t)| t))
            }
            SyntaxKind::DerefExpr => {
                let (inner, _) = self.ref_of(self.peek_place_ty(*kids.first()?)?)?;
                Some(self.deref_ty(inner))
            }
            // A list element or a map value, of a collection or of a
            // reference to one; a slice is no place.
            SyntaxKind::IndexExpr => {
                let [base, key] = kids.as_slice() else {
                    return None;
                };
                if key.kind() == SyntaxKind::RangeExpr {
                    return None;
                }
                let base = self.peek_place_ty(*base)?;
                let base = match self.ref_of(base) {
                    Some((inner, _)) => self.deref_ty(inner),
                    None => base,
                };
                let base = self.infer.resolve(self.pool(), base);
                self.list_item(base).or_else(|| self.map_value_item(base))
            }
            // The checked root of a receiver's projection chain.
            _ => self
                .peek_root
                .filter(|&(at, _)| at == e.index())
                .map(|(_, t)| t),
        }
    }

    /// The type of the shared field `e`, `Enum.Variant.name`, of a
    /// variant of a non-generic enum named in scope.
    fn peek_shared_of_variant(&self, e: NodeRef<'_>) -> Option<Ty> {
        let kids = e.kids();
        let [variant] = kids.as_slice() else {
            return None;
        };
        let heads = variant.kids();
        let [head] = heads.as_slice() else {
            return None;
        };
        if variant.kind() != SyntaxKind::FieldExpr || head.kind() != SyntaxKind::NameExpr {
            return None;
        }
        let text = self.cx.src.text(self.cx.src.first(*head));
        if self.find_local(self.sym_of(*head)).is_some() {
            return None;
        }
        let Some(crate::ty::Named::Item(def)) = self.scope_name(text) else {
            return None;
        };
        let item = self.cx.lookup.item(def)?;
        let hd_resolve::ItemData::Enum { variants, .. } = &item.data else {
            return None;
        };
        if !item.generics.is_empty() {
            return None;
        }
        let vname = self.cx.src.text(self.cx.src.last(*variant));
        if !variants.iter().any(|v| self.cx.names.text(v.name) == vname) {
            return None;
        }
        let pool = self.pool();
        let t = pool.intern_ty(&TyData::Adt(
            hd_types::AdtId::Declared(def),
            hd_types::TyList::EMPTY,
        ));
        let name = self.cx.src.text(self.cx.src.last(e));
        self.shared_param(t, name).map(|(_, ft)| ft)
    }

    /// The root of `e`'s projection chain: below every field, tuple
    /// element, parenthesis, dereference and (non-slice) index. `None`
    /// when `e` is no projection, or its root is a name, which
    /// [`Self::peek_place_ty`] reads without evaluating.
    fn projection_root(e: NodeRef<'_>) -> Option<NodeRef<'_>> {
        let mut cur = e;
        loop {
            let kids = cur.kids();
            cur = match (cur.kind(), kids.as_slice()) {
                (
                    SyntaxKind::FieldExpr | SyntaxKind::ParenExpr | SyntaxKind::DerefExpr,
                    [base, ..],
                ) => *base,
                (SyntaxKind::IndexExpr, [base, key]) if key.kind() != SyntaxKind::RangeExpr => {
                    *base
                }
                _ => break,
            };
        }
        (cur.index() != e.index()
            && !matches!(
                cur.kind(),
                SyntaxKind::NameExpr | SyntaxKind::BindingPattern
            ))
        .then_some(cur)
    }

    /// The type of the place-shaped receiver `base` whose projection
    /// chain starts at a computed value, such as `f(h).counter`
    /// (`expr.place.receiver`, `expr.place.deref`). The root is checked
    /// here, once, and waits in `place_root` for the receiver's own
    /// check. A root that is a reference makes the chain a place through
    /// it, and its type is returned; a root of any other type is a
    /// temporary, and `None` keeps its existing value receiver.
    fn computed_place_ty(&mut self, base: NodeRef<'_>) -> StageResult<Option<Ty>> {
        let Some(root) = Self::projection_root(base) else {
            return Ok(None);
        };
        debug_assert!(
            self.spec.place_root.is_none(),
            "one receiver root at a time"
        );
        let (r, t) = self.expr(root, None)?;
        self.spec.place_root_mut().set(Some((root.index(), (r, t))));
        let t = self.infer.resolve(self.pool(), t);
        if self.ref_of(t).is_none() {
            return Ok(None);
        }
        self.peek_root = Some((root.index(), t));
        let ty = self.peek_place_ty(base);
        self.peek_root = None;
        Ok(ty)
    }

    /// The type of the place `base` names through the computed root an
    /// enclosing receiver parked ([`Self::computed_place_ty`]), as in the
    /// container `f(h).items` of `f(h).items[0].bump()`; `None` when no
    /// root of `base` is parked or it is no reference.
    fn parked_place_ty(&mut self, base: NodeRef<'_>) -> Option<Ty> {
        let root = Self::projection_root(base)?;
        let (at, (_, t)) = self.spec.place_root?;
        if at != root.index() {
            return None;
        }
        let t = self.infer.resolve(self.pool(), t);
        self.ref_of(t)?;
        self.peek_root = Some((root.index(), t));
        let ty = self.peek_place_ty(base);
        self.peek_root = None;
        ty
    }

    /// The type of the place an index base `base` names: what its path
    /// or an indexed container gives ([`Self::indexed_place_ty`]), what a
    /// root an enclosing receiver parked refers to
    /// ([`Self::parked_place_ty`]), or what a computed reference root
    /// refers to, as `f(h).items` with `f` returning a `*mut`
    /// (`expr.place.receiver`). That last root is checked here and parked
    /// for the base's own check, which takes it whether or not it names a
    /// place. `None` when `base` names no place.
    pub(crate) fn index_base_place_ty(&mut self, base: NodeRef<'_>) -> StageResult<Option<Ty>> {
        if let Some(t) = self.indexed_place_ty(base)? {
            return Ok(Some(t));
        }
        if let Some(t) = self.parked_place_ty(base) {
            return Ok(Some(t));
        }
        if self.spec.place_root.is_some() {
            return Ok(None);
        }
        self.computed_place_ty(base)
    }

    /// Whether the method `name` on a receiver of type `t` takes a
    /// reference receiver, and whether it is `&mut`.
    pub(crate) fn ref_receiver_named(&mut self, t: Ty, name: &str) -> StageResult<Option<bool>> {
        Ok(self
            .ref_receiver_kind_named(t, name)?
            .map(|(mutable, _)| mutable))
    }

    /// [`Self::ref_receiver_named`] with the receiver's kind
    /// ([`Self::ref_receiver_kind`]).
    pub(crate) fn ref_receiver_kind_named(
        &mut self,
        t: Ty,
        name: &str,
    ) -> StageResult<Option<(bool, bool)>> {
        Ok(self
            .receiver_method(t, name)?
            .and_then(|method| self.ref_receiver_kind(method)))
    }

    /// The method a call of `name` on a receiver of type `t` resolves to,
    /// when its declaration fixes how the receiver is passed.
    fn receiver_method(&mut self, t: Ty, name: &str) -> StageResult<Option<DefId>> {
        let t = self.norm_ty(t);
        if matches!(self.resolved(t), Ty::NEVER | Ty::POISON) {
            return Ok(None);
        }
        Ok(match self.resolve_method(t, name)? {
            // A trait value passes its payload to a reference receiver
            // itself (`trait.dyn.ref.member`), or a bare one has none
            // (`trait.dyn.ref.member`); the call decides.
            Some(Hit::Trait { choice, .. }) if choice.0 == ChoiceKind::TraitValue => None,
            Some(
                Hit::Inherent { method, .. }
                | Hit::Trait { method, .. }
                | Hit::Choice { method, .. }
                | Hit::Pending { method, .. },
            ) => Some(method),
            _ => None,
        })
    }

    /// Whether reference type `t` has a method `name` of its own that
    /// takes the reference by value, as `impl Iterator for &mut I` gives
    /// `last(self)` (`ref.read.auto.by-value`). An impl whose head fits
    /// `t` counts only when no bound of it fails: `*mut dyn Users` fits
    /// the head of `impl Iterator for *mut I`, but `dyn Users` is no
    /// iterator. Cost: the method lookup, then per impl candidate one goal
    /// per bound the head leaves open.
    pub(crate) fn own_value_method(&mut self, t: Ty, name: &str) -> StageResult<bool> {
        Ok(self.own_value_pick(t, name)?.is_some())
    }

    fn own_value_pick(&mut self, t: Ty, name: &str) -> StageResult<Option<Hit>> {
        let hit = self.resolve_method(t, name)?;
        let (method, cands) = match &hit {
            Some(Hit::Inherent { method, .. } | Hit::Trait { method, .. }) => (*method, None),
            Some(Hit::Choice { method, cands, .. }) => (*method, Some(cands)),
            _ => return Ok(None),
        };
        if self.ref_receiver_kind(method).is_some() {
            return Ok(None);
        }
        let Some(cands) = cands else {
            return Ok(hit);
        };
        for c in &cands.cands {
            if self.candidate_may_apply(c, t)? {
                return Ok(hit);
            }
        }
        Ok(None)
    }

    /// The receiver of `base.name(...)`, checked once. When the method
    /// takes `&self` or `&mut self` and `base` is place-shaped
    /// (`fn.method.auto-address`), it is the reference to the place and
    /// the type of the value it refers to; a receiver that already is a
    /// reference is passed on. Otherwise it is `base`'s value.
    ///
    /// A `&self` or `&mut self` receiver's address is a local reference,
    /// for a call and a bound method reference alike
    /// ([`hd_tir::ir::ref_word::LOCAL`]).
    pub(crate) fn auto_address(&mut self, base: NodeRef<'_>, name: &str) -> StageResult<Receiver> {
        // The root slot belongs to this receiver: a root parked here is
        // taken by the receiver's own check before this returns, so no
        // checked value outlives the expression that stands for it.
        self.auto_address_with(base, name, false)
    }

    pub(crate) fn auto_address_call(
        &mut self,
        base: NodeRef<'_>,
        name: &str,
    ) -> StageResult<Receiver> {
        self.auto_address_with(base, name, true)
    }

    fn auto_address_with(
        &mut self,
        base: NodeRef<'_>,
        name: &str,
        recover: bool,
    ) -> StageResult<Receiver> {
        let outer = self.spec.place_root_mut().take();
        let r = self.receiver_of(base, name, recover);
        debug_assert!(
            r.is_err() || self.spec.place_root.is_none(),
            "a receiver's check takes its parked root"
        );
        self.spec.place_root_mut().set(outer);
        r
    }

    /// The type of the place-shaped receiver `base`: what its path names,
    /// what its computed root refers to ([`Self::computed_place_ty`],
    /// which parks that root for the receiver's check), or what an
    /// indexed container gives ([`Self::indexed_place_ty`]).
    fn receiver_place_ty(&mut self, base: NodeRef<'_>) -> StageResult<Option<Ty>> {
        if let Some(t) = self.peek_place_ty(base) {
            return Ok(Some(t));
        }
        if let Some(t) = self.computed_place_ty(base)? {
            return Ok(Some(t));
        }
        self.indexed_place_ty(base)
    }

    /// The type of the place-shaped receiver `base`, without checking it
    /// or parking a root: what its path names, or, through a
    /// trait-indexed container (`grid[i][j]`, `rows[i].cells[j] = v`
    /// with `grid` and `rows` indexed by `Index`), what a rolled-back
    /// trial of it gives (`expr.index.trait.nested`). `None` when `base`
    /// names no place this finds.
    pub(crate) fn indexed_place_ty(&mut self, base: NodeRef<'_>) -> StageResult<Option<Ty>> {
        let mut bt = self.peek_place_ty(base);
        let mut indexed = base;
        let container = loop {
            match indexed.kind() {
                SyntaxKind::IndexExpr => break indexed.children().next(),
                SyntaxKind::FieldExpr | SyntaxKind::ParenExpr => {
                    let Some(parent) = indexed.children().next() else {
                        break None;
                    };
                    indexed = parent;
                }
                _ => break None,
            }
        };
        if bt.is_none()
            && let Some(container) = container
        {
            // A trait's output can depend on its key's type. Resolve the
            // indexed receiver in a rolled-back trial before choosing
            // the method's shared or mutable accessor. The real place
            // still evaluates its receiver and key exactly once.
            // A parked root is handed to the trial, and the rollback
            // parks it again for the receiver (`place_root` is logged).
            bt = self.trial(|this| {
                let diags = this.diags.mark();
                // Extend place lookup for trait indexing. A built-in
                // temporary index keeps its existing owned-value receiver.
                let (r, t) = this.expr(container, None)?;
                let mut container_ty = t;
                while let Some((inner, _)) = this.ref_of(container_ty) {
                    container_ty = inner;
                }
                if this.index_kind(container_ty).is_some() {
                    return Ok(Settle::Undo(None));
                }
                // The receiver's check takes the container back, so the
                // trial checks each node once.
                this.spec
                    .place_root_mut()
                    .set(Some((container.index(), (r, t))));
                let (_, ty) = this.expr(base, None)?;
                let ty = this.normalize_deep(ty)?;
                let known = !this.pool().has_infer(ty) && this.diags.errors_since(diags) == 0;
                Ok(Settle::Undo(known.then_some(ty)))
            })?;
        }
        Ok(bt)
    }

    /// [`Self::auto_address`] with the root slot free.
    fn receiver_of(
        &mut self,
        base: NodeRef<'_>,
        name: &str,
        recover: bool,
    ) -> StageResult<Receiver> {
        let Some(bt) = self.receiver_place_ty(base)? else {
            return self.value_receiver(base);
        };
        let via_ref = self.ref_of(bt);
        let vt = match via_ref {
            Some((inner, _)) => self.deref_ty(inner),
            None => bt,
        };
        let vt = self.norm_ty(vt);
        let usable = !matches!(self.resolved(vt), Ty::NEVER | Ty::POISON);
        let pick = if usable {
            self.resolve_method(vt, name)?
        } else {
            None
        };
        let method = match &pick {
            Some(Hit::Trait { choice, .. }) if choice.0 == ChoiceKind::TraitValue => None,
            Some(
                Hit::Inherent { method, .. }
                | Hit::Trait { method, .. }
                | Hit::Choice { method, .. }
                | Hit::Pending { method, .. },
            ) => Some(*method),
            _ => None,
        };
        // A method promoted from an embedded struct takes the address of
        // that part of the place (`names.promoted.path`).
        let mut part = Vec::new();
        let mut kind = method.and_then(|m| self.ref_receiver_kind(m));
        if kind.is_none()
            && self.is_struct_ty(vt)
            && let Some(path) = self.promoted_method_path(vt, name)
        {
            let mut pt = vt;
            for step in &path {
                let Some((idx, ft)) = self.field_of(pt, step) else {
                    return self.value_receiver(base);
                };
                part.push((idx, ft));
                pt = ft;
            }
            kind = self.ref_receiver_kind_named(pt, name)?;
        }
        // Normal applicable methods and promoted paths always win. Only
        // a genuinely absent pick can recover a unique failed declaration.
        let carried = if recover && usable && pick.is_none() && part.is_empty() {
            // Before recovering a referent's failed declaration, a
            // reference's own applicable by-value method still wins.
            if via_ref.is_some()
                && let Some(own) = self.own_value_pick(bt, name)?
            {
                let (r, t) = self.expr(base, None)?;
                return Ok(Receiver::Value(r, t, ReceiverPick::OwnValue(own)));
            }
            // The witness keeps the variables it made for its replay, so
            // they are not made in a speculation.
            let failed = self.unmet_inherent_bound(vt, name);
            if let Some(failed) = failed {
                kind = self.ref_receiver_kind(failed.method);
                ReceiverPick::Failed(Box::new(failed))
            } else {
                ReceiverPick::Absent(vt)
            }
        } else {
            ReceiverPick::Unlooked
        };
        let Some((mutable, counted)) = kind else {
            let (r, t) = self.expr(base, None)?;
            return Ok(Receiver::Value(r, t, carried));
        };
        if via_ref.is_some() && part.is_empty() {
            // A reference receiver: the method refers to what it refers to.
            let (r, t) = self.expr(base, None)?;
            let passed = if matches!(carried, ReceiverPick::Failed(_)) {
                self.pass_reference_receiver_kind(r, t, (mutable, counted), name, base)
            } else {
                self.pass_reference_receiver(r, t, name, base)?
            };
            let (r, t) = passed.unwrap_or_else(|| self.poison(base));
            return Ok(Receiver::Addressed(r, t, carried));
        }
        if counted {
            // `fn.method.counted-self.place`: no counted reference to a place.
            self.counted_self_on_value(base, name, false);
            self.expr(base, None)?;
            let (r, t) = self.poison(base);
            return Ok(Receiver::Addressed(r, t, carried));
        }
        let (r, t) = self.address_of_place(base, name, mutable, part)?;
        Ok(Receiver::Addressed(r, t, carried))
    }

    /// The receiver `base` checked as a value: the call takes it some
    /// other way than by its place's address.
    fn value_receiver(&mut self, base: NodeRef<'_>) -> StageResult<Receiver> {
        let (r, t) = self.expr(base, None)?;
        Ok(Receiver::Value(r, t, ReceiverPick::Unlooked))
    }

    /// The reference that a call of `name`, a method taking `&self` or
    /// (`mutable`) `&mut self`, takes to the place-shaped receiver `base`
    /// that holds its value (`fn.method.auto-address`), with the type of
    /// that value. An error leaves a poisoned receiver.
    ///
    /// It is a local reference, `&T` or `&mut T`, marked
    /// `ref_word::LOCAL`, for a call and a bound method reference alike
    /// (`ref.local.self.keep`, `fn.ref.bound.address`).
    pub(crate) fn address_of_place(
        &mut self,
        base: NodeRef<'_>,
        name: &str,
        mutable: bool,
        part: Vec<(u32, Ty)>,
    ) -> StageResult<(Ref, Ty)> {
        let use_ = if mutable {
            crate::refs::PlaceUse::MutRef
        } else {
            crate::refs::PlaceUse::Ref
        };
        let Some(op) = self.place_of(base, None, use_)? else {
            return Ok(self.poison(base));
        };
        let op = if part.is_empty() {
            op
        } else {
            self.part_place(op, part, base)
        };
        let place = match op {
            Operand::Place(p) => {
                if mutable && !self.place_writable(&p, Use::Receiver(name), base) {
                    // The receiver is still read, so its binding is used.
                    self.read_place(&p, base);
                    return Ok(self.poison(base));
                }
                if mutable
                    && self.cx.source_facts.is_some()
                    && let Root::Local(l, _) = p.root
                {
                    self.spec.ref_taken_mut().push(l);
                }
                p
            }
            Operand::Value(v, t) => {
                if matches!(self.resolved(t), Ty::POISON | Ty::NEVER) || v.0 == NONE {
                    return Ok(self.poison(base));
                }
                if mutable {
                    self.not_a_place_receiver(name, base);
                    return Ok(self.poison(base));
                }
                self.new_object_place(v, t, base)
            }
        };
        let inner = self.resolved(place.ty);
        let rt = self.ref_ty(inner, mutable, false);
        let r = self.make_ref(&place, mutable, rt, base);
        Ok((self.local_receiver(r), place.ty))
    }

    /// The receiver of a store through an operator trait's `&mut self`
    /// method `name` (`IndexSet::index_set` for `r[k] = v`, `Update::update`
    /// for `v() = x`): a reference to the place `base` names, which must be
    /// writable (`fn.method.auto-address.place-writable`), or the `&mut`
    /// reference `base` evaluates to. Returns the reference and the type
    /// of the value it refers to, or `None` once an error is reported.
    pub(crate) fn store_receiver(
        &mut self,
        base: NodeRef<'_>,
        name: &str,
    ) -> StageResult<Option<(Ref, Ty)>> {
        if self
            .index_base_place_ty(base)?
            .is_some_and(|t| self.ref_of(t).is_none())
        {
            let (r, t) = self.address_of_place(base, name, true, Vec::new())?;
            return Ok((t != Ty::POISON).then_some((r, t)));
        }
        let (r, t) = self.expr(base, None)?;
        Ok(self.stored_through(r, t, name, base))
    }

    /// [`Self::store_receiver`] for a receiver that is no place: a `&mut`
    /// reference passes on; a read-only one, or a value, has nothing the
    /// store could change.
    pub(crate) fn stored_through(
        &mut self,
        r: Ref,
        t: Ty,
        name: &str,
        base: NodeRef<'_>,
    ) -> Option<(Ref, Ty)> {
        if r.0 == NONE || matches!(self.resolved(t), Ty::POISON | Ty::NEVER) {
            return None;
        }
        match self.ref_of(t) {
            Some((inner, true)) => {
                let vt = self.deref_ty(inner);
                let counted = self.ref_counted(t).unwrap_or(true);
                let rt = self.ref_ty(self.resolved(inner), true, counted);
                Some((self.retype(r, rt, base.index()), vt))
            }
            Some((_, false)) => {
                self.read_only_receiver(name, t, base);
                None
            }
            None => {
                self.not_a_place_receiver(name, base);
                None
            }
        }
    }

    /// A receiver `r` of reference type `t` for a method `name` that takes
    /// a reference receiver: `r` itself, as the receiver's reference, with
    /// the type of the value it refers to. `None` when `t` is no reference
    /// or the method takes its receiver another way.
    pub(crate) fn pass_reference_receiver(
        &mut self,
        r: Ref,
        t: Ty,
        name: &str,
        base: NodeRef<'_>,
    ) -> StageResult<Option<(Ref, Ty)>> {
        let Some((inner, rm)) = self.ref_of(t) else {
            return Ok(None);
        };
        let vt = self.deref_ty(inner);
        let Some(mutable) = self.ref_receiver_named(vt, name)? else {
            return Ok(None);
        };
        if mutable && !rm {
            self.read_only_receiver(name, t, base);
            return Ok(Some(self.poison(base)));
        }
        let counted = self.ref_counted(t).unwrap_or(true);
        // `fn.method.counted-self.local-receiver`: a `*self` call through
        // a local reference would make it counted.
        if !counted && self.counted_receiver_named(vt, name)? {
            self.local_ref_escapes(base, crate::local_refs::Escape::CountedSelf);
        }
        let rt = self.ref_ty(self.resolved(vt), mutable, counted);
        Ok(Some((self.retype(r, rt, base.index()), vt)))
    }

    fn pass_reference_receiver_kind(
        &mut self,
        r: Ref,
        t: Ty,
        (mutable, method_counted): (bool, bool),
        name: &str,
        base: NodeRef<'_>,
    ) -> Option<(Ref, Ty)> {
        let (inner, rm) = self.ref_of(t)?;
        let vt = self.deref_ty(inner);
        if mutable && !rm {
            self.read_only_receiver(name, t, base);
            return Some(self.poison(base));
        }
        let counted = self.ref_counted(t).unwrap_or(true);
        // `fn.method.counted-self.local-receiver`: a `*self` call through
        // a local reference would make it counted.
        if !counted && method_counted {
            self.local_ref_escapes(base, crate::local_refs::Escape::CountedSelf);
        }
        let rt = self.ref_ty(self.resolved(vt), mutable, counted);
        Some((self.retype(r, rt, base.index()), vt))
    }

    /// The receiver `recv` of type `rt` for a method that takes a
    /// reference receiver, `(mutable, counted)` as
    /// [`Self::ref_receiver_kind`] gives it, when the call did not take the
    /// receiver's address already: a reference passes on, `&self` on
    /// another value refers to a new object holding it, and `&mut self` on
    /// a value that is no place is an error. So is `*self` on any value
    /// (`fn.method.counted-self.temporary-error`).
    pub(crate) fn fit_receiver(
        &mut self,
        recv: Ref,
        rt: Ty,
        (mutable, counted): (bool, bool),
        name: &str,
        n: NodeRef<'_>,
    ) -> Ref {
        if recv.0 == NONE || matches!(self.resolved(rt), Ty::POISON | Ty::NEVER) {
            return recv;
        }
        if self.ref_of(self.b.ty_of(recv)).is_some() {
            return recv;
        }
        if counted {
            self.counted_self_on_value(n, name, true);
            return self.new_object_ref(recv, rt, mutable, n).0;
        }
        if mutable {
            self.not_a_place_receiver(name, n);
            return recv;
        }
        let inner = self.resolved(rt);
        let rty = self.ref_ty(inner, false, true);
        let place = self.new_object_place(recv, rt, n);
        self.make_ref(&place, false, rty, n)
    }

    /// Calls may mutably address a temporary. Bound method references keep
    /// their separate writable-place requirement through `fit_receiver`.
    pub(crate) fn fit_call_receiver(
        &mut self,
        recv: Ref,
        rt: Ty,
        (mutable, counted): (bool, bool),
        name: &str,
        n: NodeRef<'_>,
    ) -> Ref {
        if recv.0 != NONE
            && !matches!(self.resolved(rt), Ty::POISON | Ty::NEVER)
            && mutable
            && !counted
            && self.ref_of(self.b.ty_of(recv)).is_none()
        {
            let r = self.new_object_ref(recv, rt, true, n).0;
            return self.local_receiver(r);
        }
        let r = self.fit_receiver(recv, rt, (mutable, counted), name, n);
        if counted || r == recv {
            return r;
        }
        self.local_receiver(r)
    }

    /// A call's `&self` or `&mut self` receiver on a temporary: the address
    /// of the new object holding it, which the call takes as a local
    /// reference (`ref_word::LOCAL`, as [`Self::auto_address`] marks one of
    /// a place), so the object's local lives until the last use of what
    /// the call's result points into it (`ref.dep.temporary`).
    ///
    /// It is a local reference, `&T` or `&mut T`, whatever place it
    /// refers to (`ref.local.self.keep`).
    pub(crate) fn local_receiver(&mut self, r: Ref) -> Ref {
        let pool = self.pool();
        if let Some(i) = r.as_inst() {
            let b = self.b.body_mut();
            let i = i.0 as usize;
            if b.tags[i] == Tag::Ref {
                b.data[i][1] |= hd_tir::ir::ref_word::LOCAL;
                if let TyData::Ref {
                    inner,
                    mutable,
                    counted: true,
                } = pool.get(b.ty[i])
                {
                    b.ty[i] = pool.reference(inner, mutable, false);
                }
            }
        }
        r
    }

    /// Whether `recv`, the receiver value of a method call, is a reference
    /// the call took (`auto_address`) for a receiver of type `rt`.
    pub(crate) fn addressed(&mut self, recv: Ref, rt: Ty) -> bool {
        recv.0 != NONE && self.ref_of(rt).is_none() && self.ref_of(self.b.ty_of(recv)).is_some()
    }

    /// A new object holding `v`, as `&e` on a value makes one.
    fn new_object_place(&mut self, v: Ref, t: Ty, n: NodeRef<'_>) -> Place {
        let (l, d) = self.hold(v, t, n);
        self.add_flags(l, local_flags::CAPTURED_ASSIGNED);
        Place {
            root: Root::Local(l, d),
            path: vec![],
            ty: t,
        }
    }

    /// `&mut self` on a read-only reference `t`.
    fn read_only_receiver(&mut self, name: &str, t: Ty, base: NodeRef<'_>) {
        let msg = format!(
            "`{name}` takes `&mut self`, but the receiver is a read-only reference {}; take it with `&mut` to change what it refers to",
            self.show(t)
        );
        self.err(Code::NotWritable, base, &msg);
    }

    /// `fn.method.auto-address.place`: `&mut self` on a value that is no
    /// place.
    fn not_a_place_receiver(&mut self, name: &str, n: NodeRef<'_>) {
        let msg = format!(
            "`{name}` takes `&mut self`, which changes the receiver in place, but this receiver is not a variable or a field of one; bind it with `let mut` first"
        );
        self.err(Code::NotWritable, n, &msg);
    }

    /// The fix-it that makes the binding declared at `decl` writable:
    /// `let x` becomes `let mut x`, `x := e` becomes `let mut x = e`, a
    /// parameter `x: T` becomes `mut x: T`, and a receiver `self` becomes
    /// `&mut self`.
    pub(crate) fn writable_binding_fix(
        &mut self,
        binding: &str,
        short: bool,
        param: bool,
        decl: NodeIdx,
    ) {
        if decl == NodeIdx::NONE {
            return;
        }
        let src = self.cx.src;
        let mut node = src.parse.tree.node(decl);
        // A parameter's local is declared at its function.
        if param
            && node.kind() != SyntaxKind::Parameter
            && let Some(list) = hd_resolve::Src::child(node, SyntaxKind::ParameterList)
            && let Some(p) = list.children().find(|p| {
                p.kind() == SyntaxKind::Parameter
                    && if binding == "self" {
                        p.direct_token(&src.parse.tokens, TokenKind::KwSelfValue)
                            .is_some()
                    } else {
                        p.name(&src.parse.tokens)
                            .is_some_and(|t| src.text(t) == binding)
                    }
            })
        {
            node = p;
        }
        let file = src.file;
        let at = |lo: u32, hi: u32| hd_base::Span { file, lo, hi };
        match node.kind() {
            SyntaxKind::Parameter if param && binding == "self" => {
                let Some(tok) = node.direct_token(&src.parse.tokens, TokenKind::KwSelfValue) else {
                    return;
                };
                let span = src.token_span(tok);
                let edit = match node.direct_token(&src.parse.tokens, TokenKind::KwMut) {
                    Some(m) => (at(src.token_span(m).lo, span.hi), "&mut self"),
                    None => (at(span.lo, span.lo), "&mut "),
                };
                self.diags
                    .add_fix("take `&mut self`", FixSafety::Suggestion, &[edit]);
            }
            SyntaxKind::Parameter if param => {
                let Some(tok) = node.name(&src.parse.tokens) else {
                    return;
                };
                let lo = src.token_span(tok).lo;
                let title = format!("mark `{binding}` with `mut`");
                self.diags
                    .add_fix(&title, FixSafety::Suggestion, &[(at(lo, lo), "mut ")]);
            }
            SyntaxKind::BindingPattern => {
                let Some(tok) = src.tokens(node).find(|t| {
                    matches!(src.tkind(*t), Some(TokenKind::Ident | TokenKind::RawIdent))
                }) else {
                    return;
                };
                let lo = src.token_span(tok).lo;
                let title = format!("bind `{binding}` with `let mut`");
                if short {
                    // `x := e`: the token after the pattern is `:=`.
                    let next = hd_base::TokenIdx::from_raw(node.last_token().raw() + 1);
                    if src.tkind(next) != Some(TokenKind::ColonEq) {
                        return;
                    }
                    let op = src.token_span(next);
                    self.diags.add_fix(
                        &title,
                        FixSafety::Suggestion,
                        &[(at(lo, lo), "let mut "), (at(op.lo, op.hi), "=")],
                    );
                } else {
                    self.diags
                        .add_fix(&title, FixSafety::Suggestion, &[(at(lo, lo), "mut ")]);
                }
            }
            // ruled out: a binding declared by any other syntax has no `mut` spelling to suggest;
            // syntax kinds are an open set.
            _ => {}
        }
    }
}
