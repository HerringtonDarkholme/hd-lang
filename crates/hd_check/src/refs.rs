//! References (spec/lang/13-values-and-references.md): the types `&T` and
//! `&mut T`, `&e` and `&mut e` on places and on other values, `*e` and
//! writes through a reference, automatic dereference on field access and
//! method calls, and the read-only rules (`&mut T` converts to `&T`;
//! reads keep declared field types, and `&T` protects its immediate referent).
//!
//! A reference is a `Ref` of its place (`docs/compiler/tir-v2.md`,
//! "`&` and `&mut`"), which the backend lowers to the place's address
//! (`crates/hd_wasm/DESIGN.md` §23.20); a read through one is a
//! `Read` of a place through it, `[*%r]` or with the struct fields it
//! follows, `[*%r .x]`, a write a `Store` into such a place, and its
//! identity `RefIdentity`. One builder, [`Ck::place_of`], gives the
//! place of `&`, `&mut`, an automatic address and a write: `&x` on a
//! local is `Ref [$x]`, so the backend keeps `x` in a cell; a place
//! through a reference or in a data value starts at that value, as
//! `[*%r .x]` or `[*%o .k .x]`; `&e` on any other value binds it to a
//! fresh local, which is the new object. A field write is one `Store` of
//! its place (`value.rs`). Every reference keeps its type, kind included,
//! through the backend, whose layout reads the kind, so `&mut T` to `&T`
//! costs nothing.
//!
//! Identity (`ref.identity.*`): two references are the same place when
//! they hold the same address, which `r is s` and `identity_of` compare
//! in the backend.

use hd_base::{DefId, LocalId, NodeIdx, StageResult, Symbol};
use hd_diag::Code;
use hd_syntax::{NodeRef, SyntaxKind, TokenKind};
use hd_tir::ir::{
    Coercion, NONE, Place as TirPlace, PlaceRoot, Proj, ReadMode, Ref, Tag, local_flags,
};
use hd_types::AdtId;
use hd_types::{Ty, TyData};

use crate::body::{Ck, ExpectPosition, LetMutKind};
use crate::writable::Use;

/// Where a place starts (`docs/compiler/tir-v2.md`, "Places").
#[derive(Clone, Copy)]
pub(crate) enum Root {
    /// A local, with its scope depth.
    Local(LocalId, usize),
    /// A top-level binding: its name, id and type.
    Global(Symbol, DefId, Ty),
    /// The place the reference value `r` refers to, `[*%r]`, with `r`'s
    /// type.
    Deref(Ref, Ty),
}

/// What a place is built for ([`Ck::place_of`]): a reference to it (`&`,
/// `&mut`, an automatic address), which pins a list element, or a write
/// into it, which names the element where it is.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlaceUse {
    Ref,
    MutRef,
    Write,
}

/// A place a reference refers to (`ref.place.forms`): its root, the
/// struct fields read from it in order (each with the type it reads), and
/// the place's type. The types along the path are in normal form, as an
/// expression's type is ([`Ck::expr`]): a field or binding declared as a
/// projection whose self type is known names its bound type
/// (`trait.assoc.projection`).
pub(crate) struct Place {
    pub(crate) root: Root,
    pub(crate) path: Vec<(u32, Ty)>,
    pub(crate) ty: Ty,
}

/// The operand of `&` or `&mut`: a place, or another value, already
/// evaluated.
pub(crate) enum Operand {
    Place(Place),
    Value(Ref, Ty),
}

/// One comparison of the variance walk ([`Ck::variance_fits`],
/// [`Ck::readonly_reference_fits`]), with its depth; `Exact` is an
/// invariant argument, which unifies and keeps its permissions.
#[derive(Clone, Copy)]
enum Fit {
    Variance(Ty, Ty, u32),
    Readonly(Ty, Ty, u32),
    Exact(Ty, Ty, u32),
}

impl Ck<'_, '_> {
    /// `(T, mutable)` when `t` is a reference type `&T` or `&mut T`.
    pub(crate) fn ref_of(&self, t: Ty) -> Option<(Ty, bool)> {
        let pool = self.pool();
        match pool.get(self.infer.resolve(pool, t)) {
            TyData::Ref { inner, mutable, .. } => Some((inner, mutable)),
            _ => None,
        }
    }

    /// Whether the reference type `t` is counted, `*T` or `*mut T`
    /// (`ref.type.kind-distinct`): `Some(false)` for a local `&T` or
    /// `&mut T`, `None` for any other type.
    pub(crate) fn ref_counted(&self, t: Ty) -> Option<bool> {
        let pool = self.pool();
        match pool.get(self.infer.shallow(pool, t)) {
            TyData::Ref { counted, .. } => Some(counted),
            _ => None,
        }
    }

    /// The reference type to `inner` of the given access and kind.
    pub(crate) fn ref_ty(&self, inner: Ty, mutable: bool, counted: bool) -> Ty {
        self.pool().reference(inner, mutable, counted)
    }

    /// A read through a reference has the referent's type, whatever the
    /// reference's permission (`types.value.writable-places`).
    pub(crate) fn deref_ty(&self, inner: Ty) -> Ty {
        self.infer.resolve(self.pool(), inner)
    }

    /// For each type parameter of `def`, whether `def` is an enum whose
    /// variant payload fields and shared fields hold that parameter only as
    /// a whole field (`ref.convert.readonly-payload`): `Option[T]`'s `T`,
    /// or any user enum's alike. Beneath a readonly reference such an
    /// argument converts as a covariant one does. Cost: one walk of the
    /// enum's declared field types per query.
    fn whole_payload_params(&self, def: DefId) -> Vec<bool> {
        let Some(item) = self.cx.lookup.item(def) else {
            return Vec::new();
        };
        let hd_resolve::ItemData::Enum {
            shared, variants, ..
        } = &item.data
        else {
            return Vec::new();
        };
        let global = self.cx.names.pool;
        let mut seen = vec![hd_resolve::variance::Seen::default(); item.generics.len()];
        let no_variance = |_: DefId| Vec::new();
        for field in shared.iter().chain(variants.iter().flat_map(|v| &v.fields)) {
            match global.get(field.ty) {
                TyData::Param(p) if p.owner == def => {}
                _ => hd_resolve::variance::walk(global, field.ty, 1, def, &no_variance, &mut seen),
            }
        }
        seen.iter()
            .map(|s| *s == hd_resolve::variance::Seen::default())
            .collect()
    }

    /// `ref.convert.readonly-covariant`, `ref.convert.readonly-payload`:
    /// representation-preserving permission weakening through a readonly
    /// container reference. A mutable reference and an invariant argument keep
    /// their exact operands. The caller rolls back a failed inference trial.
    pub(crate) fn readonly_reference_fits(&mut self, from: Ty, to: Ty) -> bool {
        self.fits(Fit::Readonly(from, to, 0))
    }

    /// Representation-preserving variance inside a function signature.
    /// Unlike a readonly container reference, an ordinary optional or invariant
    /// argument cannot weaken permissions (`types.option.invariant`).
    pub(crate) fn variance_fits(&mut self, from: Ty, to: Ty) -> bool {
        self.fits(Fit::Variance(from, to, 0))
    }

    /// The variance walk from `first` ([`hd_base::stack::all`]): parts are
    /// pushed in reverse, so inference unifies in the order the rules name
    /// them; the callers roll back a failed walk. One step per pair of
    /// parts, each with one [`Ck::perm_fits`] walk at most.
    fn fits(&mut self, first: Fit) -> bool {
        hd_base::stack::all(first, |fit, stack| self.fit_step(fit, stack))
    }

    /// One step of [`Ck::fits`]: false when the pair does not fit here,
    /// else pushes what its parts must fit.
    fn fit_step(&mut self, fit: Fit, stack: &mut Vec<Fit>) -> bool {
        let pool = self.pool();
        let (readonly, from, to, depth) = match fit {
            Fit::Variance(from, to, depth) => (false, from, to, depth),
            Fit::Readonly(from, to, depth) => (true, from, to, depth),
            Fit::Exact(a, b, d) => {
                return self.infer.unify(pool, a, b).is_ok() && self.perm_fits(a, b, false, d);
            }
        };
        if depth > hd_base::limits::TYPE_DEPTH {
            return false;
        }
        let from = self.infer.resolve(pool, from);
        let to = self.infer.resolve(pool, to);
        if from == to {
            return true;
        }
        let d = depth + 1;
        let part = |a, b| {
            if readonly {
                Fit::Readonly(a, b, d)
            } else {
                Fit::Variance(a, b, d)
            }
        };
        match (pool.get(from), pool.get(to)) {
            (TyData::Fn { .. }, TyData::Fn { .. })
            | (TyData::Ref { .. }, TyData::Ref { mutable: false, .. })
                if !readonly =>
            {
                stack.push(Fit::Readonly(from, to, depth));
            }
            // A counted reference lends itself as a local one
            // (`ref.convert.lend`); a local one never becomes counted.
            (
                TyData::Ref {
                    inner: a,
                    counted: ka,
                    ..
                },
                TyData::Ref {
                    inner: b,
                    mutable: false,
                    counted: kb,
                },
            ) if ka || !kb => stack.push(Fit::Readonly(a, b, d)),
            (TyData::Adt(AdtId::Declared(def), a), TyData::Adt(AdtId::Declared(other), b))
                if def == other =>
            {
                let (a, b) = (pool.list_items(a), pool.list_items(b));
                if a.len() != b.len() {
                    return false;
                }
                let variance = self.declared_variances(def);
                let whole = if readonly {
                    self.whole_payload_params(def)
                } else {
                    Vec::new()
                };
                stack.extend(a.iter().zip(b).enumerate().rev().map(|(i, (&a, &b))| {
                    match variance.get(i).copied().unwrap_or(0) {
                        1 => part(a, b),
                        _ if whole.get(i) == Some(&true) => Fit::Readonly(a, b, d),
                        -1 if !readonly => Fit::Variance(b, a, d),
                        _ => Fit::Exact(a, b, d),
                    }
                }));
            }
            (
                TyData::Adt(AdtId::Product { rest: ar }, a),
                TyData::Adt(AdtId::Product { rest: br }, b),
            ) => {
                let (a, b) = (pool.list_items(a), pool.list_items(b));
                if a.len() != b.len() || ar != br {
                    return false;
                }
                stack.extend(a.iter().zip(b).rev().map(|(&a, &b)| part(a, b)));
            }
            // Function inputs reverse the conversion; results preserve it.
            // Nested rows stay invariant (`types.variance.function`). A
            // top-level function value fits its row after this trial.
            (
                TyData::Fn {
                    params: a,
                    result: ar,
                    row: aw,
                    suspends: ac,
                    inputs: ai,
                    deps: ad,
                },
                TyData::Fn {
                    params: b,
                    result: br,
                    row: bw,
                    suspends: bc,
                    inputs: bi,
                    deps: bd,
                },
            ) if ac == bc && ai == bi && self.fn_deps_fit(ad, bd) => {
                let (a, b) = (pool.list_items(a), pool.list_items(b));
                if a.len() != b.len() || (depth != 0 && !self.rows_equal(aw, bw)) {
                    return false;
                }
                stack.push(Fit::Variance(ar, br, d));
                stack.extend(a.iter().zip(b).rev().map(|(&a, &b)| Fit::Variance(b, a, d)));
            }
            _ => {
                return self.infer.unify(pool, from, to).is_ok()
                    && self.perm_fits(from, to, !readonly && self.option_arg(from).is_none(), d);
            }
        }
        true
    }

    /// What the value `v` reads when it is a `Read` through a reference
    /// value, `[*%r .f .g]`: the reference `%r`, whether it is `&mut`, and
    /// the struct fields and tuple elements the read follows from the
    /// referent.
    pub(crate) fn read_through(&mut self, v: Ref) -> Option<(Ref, bool, Vec<u32>)> {
        let i = v.as_inst()?;
        let body = self.b.body_mut();
        if body.tags[i.0 as usize] != Tag::Read {
            return None;
        }
        let p = body.decode_place(body.data[i.0 as usize][0])?;
        let (PlaceRoot::Value(r), [Proj::Deref, fields @ ..]) = (p.root, p.proj.as_slice()) else {
            return None;
        };
        let path = fields
            .iter()
            .map(|f| match f {
                Proj::Field(k) => Some(*k),
                _ => None,
            })
            .collect::<Option<Vec<u32>>>()?;
        let (_, m) = self.ref_of(self.b.ty_of(r))?;
        Some((r, m, path))
    }

    /// Reads through the reference `r` of type `rt` (`*r`, or an automatic
    /// dereference): `Read [*%r]`. A field step on it extends the place
    /// ([`Ck::field_read`]).
    pub(crate) fn emit_deref(&mut self, r: Ref, rt: Ty, at: NodeIdx) -> (Ref, Ty) {
        let Some((inner, _)) = self.ref_of(rt) else {
            return (r, rt);
        };
        let t = self.deref_ty(inner);
        if r.0 == NONE {
            return (self.b.emit(Tag::Poison, NONE, NONE, t, at), t);
        }
        let word = self.b.place(&TirPlace {
            root: PlaceRoot::Value(r),
            proj: vec![Proj::Deref],
        });
        let value = self.b.emit(Tag::Read, word, ReadMode::Use as u32, t, at);
        self.inherit_report_cause(value, r);
        (value, t)
    }

    /// Field or element `idx`, of type `ft`, of the struct or tuple value
    /// `base`. When `base` is a `Read` through a reference that nothing
    /// uses yet (the last instruction), the field extends its place, so
    /// `p.x` through `&Point` is one `Read [*%r .x]` that loads only `x`,
    /// and a move of it is a move out of the referent
    /// (`ref.move.out-of-place`); else a read of the field
    /// ([`hd_tir::ir::TirBuilder::field`]).
    pub(crate) fn field_read(&mut self, base: Ref, idx: u32, ft: Ty, at: NodeIdx) -> Ref {
        let last = base
            .as_inst()
            .is_some_and(|i| i.0 as usize + 1 == self.b.body_mut().len());
        if last
            && self.is_value_record_ty(self.b.ty_of(base))
            && let Some((r, _, mut path)) = self.read_through(base)
        {
            path.push(idx);
            let mut proj = vec![Proj::Deref];
            proj.extend(path.into_iter().map(Proj::Field));
            let i = base.0 as usize;
            // The old place's record, made just before the read, goes
            // with it.
            let body = self.b.body_mut();
            let old = body.data[i][0] as usize;
            if body
                .extra
                .get(old)
                .is_some_and(|&n| old + 1 + n as usize == body.extra.len())
            {
                body.extra.truncate(old);
            }
            let word = self.b.place(&TirPlace {
                root: PlaceRoot::Value(r),
                proj,
            });
            let body = self.b.body_mut();
            body.data[i][0] = word;
            body.ty[i] = ft;
            self.report_origins
                .set_value(base, None, self.open_trials != 0);
            return base;
        }
        let value = self.b.field(base, idx, ReadMode::Use, ft, at);
        self.report_origins
            .set_value(value, None, self.open_trials != 0);
        value
    }

    /// The value `r` of type `t` as an index base (`ref.read.index.declared`):
    /// a reference to a list, map or string is read through, so the index
    /// names an element of the referenced value; any other value is
    /// returned unchanged.
    pub(crate) fn deref_index_base(&mut self, r: Ref, t: Ty, at: NodeIdx) -> (Ref, Ty) {
        let Some((inner, _)) = self.ref_of(t) else {
            return (r, t);
        };
        if self.index_kind(inner).is_none() {
            return (r, t);
        }
        self.emit_deref(r, t, at)
    }

    /// Replaces the value the reference `r` of type `rt` refers to with
    /// `v` (`*r = v`): `Store [*%r] v`.
    pub(crate) fn emit_ref_store(&mut self, r: Ref, rt: Ty, v: Ref, at: NodeIdx) {
        let Some((inner, _)) = self.ref_of(rt) else {
            return;
        };
        let v = self.retype(v, inner, at);
        self.store_through(r, &[], v, at);
    }

    /// `Store [*%r .f ..] v`: replaces the value at the struct field path
    /// `fields` in what the reference `r` refers to (all of it for no
    /// path). A poisoned reference stores nothing.
    fn store_through(&mut self, r: Ref, fields: &[u32], v: Ref, at: NodeIdx) {
        if r.0 == NONE {
            return;
        }
        self.note_ref_write(r);
        let mut proj = vec![Proj::Deref];
        proj.extend(fields.iter().map(|k| Proj::Field(*k)));
        let word = self.b.place(&TirPlace {
            root: PlaceRoot::Value(r),
            proj,
        });
        // Alias targets of an arbitrary reference store have no proven
        // single construction here. Invalidate earlier provenance lazily
        // by existing instruction order, without scanning maps or TIR.
        self.report_origins.invalidate_before(
            u32::try_from(self.b.body().len()).unwrap_or(u32::MAX),
            self.open_trials != 0,
        );
        self.b.emit(Tag::Store, word, v.0, Ty::VOID, at);
    }

    /// A store through the reference `r`: when `r` is a read of a local
    /// `&mut` reference, each closure that captures it changes a capture
    /// (`fn.trait.read-only.through`).
    fn note_ref_write(&mut self, r: Ref) {
        let mut cur = r;
        loop {
            let Some(i) = cur.as_inst() else {
                return;
            };
            let i = i.0 as usize;
            let body = self.b.body_mut();
            match body.tags[i] {
                Tag::Coerce if body.row_adaptation(i).is_none() => cur = Ref(body.data[i][0]),
                Tag::Read => {
                    let Some(l) = body.local_read(i) else {
                        return;
                    };
                    let t = body.local_ty[l.idx()];
                    if matches!(
                        self.pool().get(self.infer.resolve(self.pool(), t)),
                        TyData::Ref {
                            mutable: true,
                            counted: false,
                            ..
                        }
                    ) {
                        self.note_capture_write_of(l);
                    }
                    return;
                }
                _ => return,
            }
        }
    }

    /// `v` with the type `to`, which differs from `v`'s at most in views
    /// and reference permissions, so the change is a static one.
    pub(crate) fn retype(&mut self, v: Ref, to: Ty, at: NodeIdx) -> Ref {
        let from = self.b.ty_of(v);
        if v.0 == NONE || from == to || matches!(from, Ty::NEVER | Ty::POISON) {
            return v;
        }
        let value = self.b.coerce(Coercion::Weaken, NONE, v, to, at);
        self.inherit_report_cause(value, v);
        value
    }

    /// `&e` and `&mut e` (`ref.expr.place`, `ref.expr.allocate`).
    pub(crate) fn ref_expr(&mut self, n: NodeRef<'_>, want: Option<Ty>) -> StageResult<(Ref, Ty)> {
        let pool = self.pool();
        let mutable = n
            .direct_token(&self.cx.src.parse.tokens, TokenKind::KwMut)
            .is_some();
        let [e] = n.parts();
        // A trait value reference converts the whole reference
        // (`trait.dyn.ref.convert`), so its trait value type is no expected
        // type for the operand.
        let want_inner = want
            .filter(|w| self.dyn_ref_of(*w).is_none())
            .and_then(|w| self.ref_of(w))
            .map(|(i, _)| i);
        let use_ = if mutable {
            PlaceUse::MutRef
        } else {
            PlaceUse::Ref
        };
        let Some(op) = self.place_of(e, want_inner, use_)? else {
            return Ok(self.poison(n));
        };
        let place = match op {
            Operand::Place(p) => {
                if mutable && !self.place_writable(&p, Use::Ref, e) {
                    return Ok(self.poison(n));
                }
                if mutable
                    && self.cx.source_facts.is_some()
                    && let Root::Local(l, _) = p.root
                {
                    self.ref_taken.push(l);
                }
                p
            }
            Operand::Value(v, t) => {
                let resolved = self.infer.resolve(pool, t);
                // `()` has no value word (`tuple_expr`), but `&()` still
                // refers to a new object holding it (`ref.expr.allocate`):
                // a `void` local, as `value := ()` binds one.
                if matches!(resolved, Ty::POISON | Ty::NEVER)
                    || (v.0 == NONE && resolved != Ty::VOID)
                {
                    return Ok(self.poison(n));
                }
                // `ref.static.literal`: `&` of a constant literal refers to
                // the constant, which the backend places in static data
                // once per distinct value, as rustc promotes `&2`. No local
                // holds it, so the reference is static wherever it goes.
                if !mutable && v.0 != NONE && is_literal(e) && self.b.const_of(v).is_some() {
                    let inner = self.resolved(self.infer.resolve(pool, t));
                    let rt = self.ref_ty(inner, false, false);
                    let word = self.b.place(&TirPlace {
                        root: PlaceRoot::Value(v),
                        proj: vec![],
                    });
                    return Ok((self.b.emit(Tag::Ref, word, 0, rt, n.index()), rt));
                }
                // A new object holds a copy of the value (`ref.expr.allocate`).
                let (l, d) = self.hold(v, t, e);
                // The closures share the new local (a cell); the `set`
                // closure assigns it.
                self.add_flags(l, local_flags::CAPTURED_ASSIGNED);
                Place {
                    root: Root::Local(l, d),
                    path: vec![],
                    ty: t,
                }
            }
        };
        let inner = self.resolved(self.infer.resolve(pool, place.ty));
        // `ref.expr.kind.always-local`: whatever type is expected.
        let rt = self.ref_ty(inner, mutable, false);
        let r = self.make_ref(&place, mutable, rt, n);
        Ok((r, rt))
    }

    /// Writes a field path of an already evaluated reference `r`:
    /// `Store [*%r .f ..] v`. The RHS is already evaluated too; only this
    /// field is replaced. `ty` is the stored field's type, the place's.
    pub(crate) fn store_ref_field(
        &mut self,
        r: Ref,
        path: &[(u32, Ty)],
        ty: Ty,
        v: Ref,
        n: NodeRef<'_>,
    ) {
        let inner = self.resolved(self.infer.resolve(self.pool(), ty));
        let v = self.retype(v, inner, n.index());
        let fields: Vec<u32> = path.iter().map(|(k, _)| *k).collect();
        self.store_through(r, &fields, v, n.index());
    }

    /// A new object holding `v` of type `t`, as `&e` or `&mut e` on a value
    /// that is no place makes one (`ref.expr.allocate`).
    pub(crate) fn new_object_ref(
        &mut self,
        v: Ref,
        t: Ty,
        mutable: bool,
        n: NodeRef<'_>,
    ) -> (Ref, Ty) {
        self.object_ref(v, t, (mutable, true), n)
    }

    /// A new local holding `v` of type `t`, and a counted or a local
    /// reference to it.
    pub(crate) fn object_ref(
        &mut self,
        v: Ref,
        t: Ty,
        (mutable, counted): (bool, bool),
        n: NodeRef<'_>,
    ) -> (Ref, Ty) {
        let (l, d) = self.hold(v, t, n);
        self.add_flags(l, local_flags::CAPTURED_ASSIGNED);
        let place = Place {
            root: Root::Local(l, d),
            path: vec![],
            ty: t,
        };
        let inner = self.resolved(t);
        let rt = self.ref_ty(inner, mutable, counted);
        (self.make_ref(&place, mutable, rt, n), rt)
    }

    /// Binds `v` of type `t` to a new local the body cannot name; returns
    /// it with its scope depth.
    pub(crate) fn hold(&mut self, v: Ref, t: Ty, n: NodeRef<'_>) -> (LocalId, usize) {
        let sym = self.cx.names.syms.intern("$ref");
        let l = self.b.local(t, sym, local_flags::ASSIGNED, n.index());
        self.set_local(l, v, n.index());
        (l, self.scopes.depth())
    }

    /// The place `e` names (`ref.place.forms`), as `use_` needs it: the
    /// operand of `&` or `&mut`, or the target of a write; any other
    /// expression, evaluated. A place's root is evaluated once: a local or
    /// a top-level binding is not read, and a reference, a data value, a
    /// list or an index is a value. `None` after an error.
    pub(crate) fn place_of(
        &mut self,
        e: NodeRef<'_>,
        want: Option<Ty>,
        use_: PlaceUse,
    ) -> StageResult<Option<Operand>> {
        let place = self.place_of_node(e, want, use_)?;
        // A completion's receiver checked as a place, as a REPL input's
        // shown `p.x` is, records its members as `Ck::expr` does.
        if let Some(Operand::Place(Place { ty, .. }) | Operand::Value(_, ty)) = &place {
            self.probe_at(e, *ty);
        }
        Ok(place)
    }

    fn place_of_node(
        &mut self,
        e: NodeRef<'_>,
        want: Option<Ty>,
        use_: PlaceUse,
    ) -> StageResult<Option<Operand>> {
        match e.kind() {
            SyntaxKind::ParenExpr => {
                let [inner] = e.parts();
                self.place_of(inner, want, use_)
            }
            // `(name := e)` names its binding's place (`expr.bind.one-name`).
            SyntaxKind::BindingExpr => {
                let name = self.bound_name(e)?;
                if name.kind() == SyntaxKind::BindingPattern {
                    return self.place_of(name, want, use_);
                }
                let (r, t) = self.expr(e, want)?;
                Ok(Some(Operand::Value(r, t)))
            }
            SyntaxKind::NameExpr | SyntaxKind::BindingPattern => {
                let s = self.sym_of(e);
                if let Some((l, d)) = self.find_local(s)
                    && !self.local_generics.contains_key(&l)
                {
                    let ty = self.b.local_ty(l);
                    return Ok(Some(Operand::Place(Place {
                        root: Root::Local(l, d),
                        path: vec![],
                        ty: self.norm_ty(ty),
                    })));
                }
                if self.find_local(s).is_none()
                    && let Some(g) = self.global_binding(s)
                {
                    // Reports what a read reports (initialization order); a
                    // write reads no value.
                    if use_ == PlaceUse::Write {
                        if matches!(self.global_read(s, e), crate::init::GlobalRead::Error) {
                            let v = self.poison_value(e);
                            return Ok(Some(Operand::Value(v.0, v.1)));
                        }
                    } else if let Some((r, _)) = self.global_get(s, e)
                        && self.b.ty_of(r) == Ty::POISON
                    {
                        return Ok(None);
                    }
                    return Ok(Some(Operand::Place(Place {
                        root: Root::Global(s, g.def, g.ty),
                        path: vec![],
                        ty: self.norm_ty(g.ty),
                    })));
                }
                let (r, t) = self.expr(e, want)?;
                Ok(Some(Operand::Value(r, t)))
            }
            SyntaxKind::FieldExpr => {
                let [base] = e.parts();
                let name = self.cx.src.text(self.cx.src.last(e)).to_owned();
                let global = base.kind() == SyntaxKind::NameExpr
                    && self.find_local(self.sym_of(base)).is_none()
                    && self.global_binding(self.sym_of(base)).is_some();
                if (base.kind() == SyntaxKind::NameExpr
                    && self.find_local(self.sym_of(base)).is_none()
                    && !global
                    || base.kind() == SyntaxKind::FieldExpr)
                    && let Some(v) = self.static_member_value(base, &name, want, e)?
                {
                    return Ok(Some(Operand::Value(v.0, v.1)));
                }
                let Some(b) = self.place_of(base, None, use_)? else {
                    return Ok(None);
                };
                self.field_step(b, &name, (base, e), use_)
            }
            SyntaxKind::DerefExpr => {
                let [inner] = e.parts();
                let (r, t) = self.expr(inner, None)?;
                let Some((it, _)) = self.ref_of(t) else {
                    self.not_a_reference(t, inner);
                    return Ok(None);
                };
                Ok(Some(Operand::Place(Place {
                    root: Root::Deref(r, t),
                    path: vec![],
                    ty: self.deref_ty(it),
                })))
            }
            // A list element names a slot of the list's buffer, which a
            // reference pins (`ref.elem.place`).
            SyntaxKind::IndexExpr if use_ == PlaceUse::Write => self.written_element(e),
            SyntaxKind::IndexExpr => self.elem_operand(e, use_ == PlaceUse::MutRef),
            _ => {
                let (r, t) = self.expr(e, want)?;
                Ok(Some(Operand::Value(r, t)))
            }
        }
    }

    /// The field `name` of the operand `b`: a struct field extends a
    /// place; a field of a referenced value or of a data value starts a
    /// place there; a field of any other value is a value.
    /// The place of the embedded part that `part`, a path of embedded
    /// fields, reaches from `op`, a struct place or a reference to one
    /// (`names.promoted.path`). Any other operand is returned as it is.
    pub(crate) fn part_place(
        &mut self,
        op: Operand,
        part: Vec<(u32, Ty)>,
        e: NodeRef<'_>,
    ) -> Operand {
        let Some(&(_, ty)) = part.last() else {
            return op;
        };
        let op = match op {
            Operand::Place(p) if self.ref_of(p.ty).is_some() => {
                let (r, t) = self.read_place(&p, e);
                Operand::Value(r, t)
            }
            op => op,
        };
        match op {
            Operand::Place(mut p) if self.is_struct_ty(p.ty) => {
                p.path.extend(part);
                p.ty = ty;
                Operand::Place(p)
            }
            Operand::Value(r, t) if self.ref_of(t).is_some() => Operand::Place(Place {
                root: Root::Deref(r, t),
                path: part,
                ty,
            }),
            op => op,
        }
    }

    /// The place `p` of a struct, extended to the embedded part that
    /// promotes the field `name` when the struct has no field `name`
    /// itself (`names.promoted.path`). A part reached through a value that
    /// is no struct is not followed.
    pub(crate) fn promote_place(&mut self, mut p: Place, name: &str) -> Place {
        if self.field_of(p.ty, name).is_some() {
            return p;
        }
        let Some(path) = self.promoted_field_path(p.ty, name) else {
            return p;
        };
        let saved = (p.path.len(), p.ty);
        for step in &path {
            let Some((idx, ft)) = self.field_of(p.ty, step) else {
                break;
            };
            if !self.is_struct_ty(p.ty) {
                p.path.truncate(saved.0);
                p.ty = saved.1;
                return p;
            }
            self.push_field(&mut p, idx, ft);
        }
        p
    }

    /// Extends `p` by its field `idx` of declared type `ft`, which the
    /// place reads in normal form: a field declared `S::Item` at known
    /// arguments is the bound type (`trait.assoc.projection`), so the next
    /// step and the write find its fields. O(1) for a type without
    /// projections (a pool flag).
    pub(crate) fn push_field(&mut self, p: &mut Place, idx: u32, ft: Ty) {
        let ft = self.norm_ty(ft);
        p.path.push((idx, ft));
        p.ty = ft;
    }

    fn field_step(
        &mut self,
        b: Operand,
        name: &str,
        (base, e): (NodeRef<'_>, NodeRef<'_>),
        use_: PlaceUse,
    ) -> StageResult<Option<Operand>> {
        // A tuple element of a place is a place, as a struct field is
        // (`expr.place.tuple-field`).
        let elem = match &b {
            Operand::Place(p) => self.tuple_elem_of(p.ty, name),
            Operand::Value(..) => None,
        };
        let b = match b {
            Operand::Place(mut p) if let Some((idx, et)) = elem => {
                self.push_field(&mut p, idx, et);
                return Ok(Some(Operand::Place(p)));
            }
            Operand::Place(p) if !self.is_struct_ty(p.ty) => {
                let (r, t) = self.read_place(&p, e);
                Operand::Value(r, t)
            }
            other => other,
        };
        match b {
            Operand::Place(mut p) => {
                if self.field_of(p.ty, name).is_none()
                    && let Some(path) = self.promoted_field_path(p.ty, name)
                {
                    // A promoted field is its explicit path
                    // (`names.promoted.path`).
                    for step in &path {
                        let Some((idx, ft)) = self.field_of(p.ty, step) else {
                            break;
                        };
                        self.push_field(&mut p, idx, ft);
                    }
                }
                let Some((idx, ft)) = self.field_of(p.ty, name) else {
                    self.no_field(p.ty, name, e);
                    return Ok(None);
                };
                self.check_field_visible(p.ty, name, e);
                self.push_field(&mut p, idx, ft);
                Ok(Some(Operand::Place(p)))
            }
            Operand::Value(r, t) => {
                if matches!(self.infer.resolve(self.pool(), t), Ty::POISON | Ty::NEVER) {
                    return Ok(None);
                }
                if let Some((inner, _)) = self.ref_of(t) {
                    let p = Place {
                        root: Root::Deref(r, t),
                        path: vec![],
                        ty: self.deref_ty(inner),
                    };
                    return self.field_step(Operand::Place(p), name, (base, e), use_);
                }
                let pool = self.pool();
                let inner = self.resolved(self.infer.resolve(pool, t));
                // A write to a field of a value reads it as an expression does.
                if use_ == PlaceUse::Write
                    || matches!(pool.get(inner), TyData::Adt(AdtId::Product { .. }, _))
                {
                    let (v, vt) = self.field_of_value((r, t), name, (base, e))?;
                    return Ok(Some(Operand::Value(v, vt)));
                }
                let (r, t) = self.promote_base(r, t, name, e);
                let Some((idx, ft)) = self.field_of(t, name) else {
                    // A shared enum field is a read-only place: a reference
                    // to it refers to its variant's data, and nothing
                    // changes it (`expr.place.enum-shared-field`,
                    // `data.shared.no-place`).
                    let inner = self.resolved(self.infer.resolve(pool, t));
                    if self.shared_param(inner, name).is_some() {
                        if use_ != PlaceUse::Ref {
                            self.shared_field_write(inner, name, e);
                            return Ok(None);
                        }
                        if let Some((v, vt)) = self.shared_field_ref(r, inner, name, e)
                            && let Some((ft, _)) = self.ref_of(vt)
                        {
                            let ty = self.deref_ty(ft);
                            return Ok(Some(Operand::Place(Place {
                                root: Root::Deref(v, vt),
                                path: vec![],
                                ty: self.norm_ty(ty),
                            })));
                        }
                    }
                    self.no_field(t, name, e);
                    return Ok(None);
                };
                self.check_field_visible(t, name, e);
                // A field of a struct that is no place: a value.
                let v = self.b.field(r, idx, ReadMode::Use, ft, e.index());
                Ok(Some(Operand::Value(v, ft)))
            }
        }
    }

    /// Reports a change to the shared field `name` of the enum type `t`
    /// in place (`data.shared.no-place`).
    fn shared_field_write(&mut self, t: Ty, name: &str, e: NodeRef<'_>) {
        let msg = format!(
            "the shared field `{name}` of {} is its variant's fixed data, which nothing changes; build a new value instead",
            self.show(t)
        );
        self.err(Code::NotWritable, e, &msg);
    }

    /// The element `e`, `xs[k]`, that a write through it names. A write
    /// needs only its last level writable (`ref.read.auto.write`,
    /// `ref.write.field`): when the element `Index` gives at the key is a
    /// writable reference, such as a `*mut T`, the write goes through the
    /// place `Index` lends, whatever the container's writability; else
    /// through the place `IndexMut` lends, which reports a container that
    /// cannot be written. The place's operands are checked first, in
    /// source order ([`Ck::place_operands`]), which gives the key's type,
    /// and its projections are lowered once, after them. Cost: one `Out`
    /// lookup per step of the place.
    fn written_element(&mut self, e: NodeRef<'_>) -> StageResult<Option<Operand>> {
        let mark = self.place_operands.len();
        let written = self.place_operands(e).and_then(|out| {
            if out
                .and_then(|t| self.ref_of(t))
                .is_some_and(|(_, mutable)| mutable)
            {
                self.elem_operand(e, false)
            } else {
                self.slot_operand(e)
            }
        });
        self.place_operands.truncate(mark);
        written
    }

    /// The element `e`, `xs[k]`, that a write names: the place
    /// `IndexMut` lends.
    fn slot_operand(&mut self, e: NodeRef<'_>) -> StageResult<Option<Operand>> {
        let [base, key] = e.parts();
        if self.trait_index_base(base)? {
            return self.trait_index_place(base, key, e, true, None);
        }
        let (br, bt) = self.expr(base, None)?;
        if br.0 == NONE && matches!(bt, Ty::NEVER | Ty::POISON) {
            return Ok(Some(Operand::Value(br, bt)));
        }
        let (br, bt) = self.deref_index_base(br, bt, base.index());
        self.trait_index_place(base, key, e, true, Some((br, bt)))
    }

    fn no_field(&mut self, t: Ty, name: &str, e: NodeRef<'_>) {
        if matches!(self.infer.resolve(self.pool(), t), Ty::POISON | Ty::NEVER) {
            return;
        }
        self.unknown_field(t, name, e);
    }

    fn not_a_reference(&mut self, t: Ty, n: NodeRef<'_>) {
        if matches!(self.infer.resolve(self.pool(), t), Ty::POISON | Ty::NEVER) {
            return;
        }
        let msg = format!(
            "`*` reads through a reference, but this value has type {}",
            self.show(t)
        );
        self.err(Code::TypeMismatch, n, &msg);
    }

    /// A top-level binding named `s`: its own module's, else an earlier
    /// REPL input's, else another module's public binding, which is
    /// read-only here (`module.vis.pub.binding.read-only`).
    pub(crate) fn global_binding(&self, s: Symbol) -> Option<crate::init::InputBinding> {
        let init = self.cx.init.borrow();
        init.globals
            .get(&s)
            .map(crate::init::Global::binding)
            .or_else(|| init.earlier.get(&s).copied())
            .or_else(|| {
                let (def, ty) = self.imported_binding(s)?;
                Some(crate::init::InputBinding {
                    def,
                    ty,
                    short: false,
                    mutable: false,
                })
            })
    }

    /// Reads the place `p`: its root, then each struct field on its path.
    /// Inside a closure the reads capture what they name.
    pub(crate) fn read_place(&mut self, p: &Place, n: NodeRef<'_>) -> (Ref, Ty) {
        let (mut v, mut t) = self.read_root(p.root, n);
        for &(idx, ft) in &p.path {
            v = self.field_read(v, idx, ft, n.index());
            t = ft;
        }
        // The value read has the place's normal-form type, as an
        // expression's has ([`Ck::expr`]).
        (v, self.norm_ty(t))
    }

    fn read_root(&mut self, root: Root, n: NodeRef<'_>) -> (Ref, Ty) {
        match root {
            Root::Local(l, d) => self.read_local(l, d, n),
            Root::Global(s, def, ty) => self
                .global_get(s, n)
                .unwrap_or_else(|| (self.b.read_global(def, ReadMode::Use, ty, n.index()), ty)),
            Root::Deref(r, rt) => self.emit_deref(r, rt, n.index()),
        }
    }

    /// The reference to the place `p`: a `Ref` of the place
    /// (`docs/compiler/tir-v2.md`, "`&` and `&mut`"), the address the
    /// backend makes of it. An element's index, which a local holds, is
    /// read for the place's element projection.
    pub(crate) fn make_ref(&mut self, p: &Place, mutable: bool, rt: Ty, n: NodeRef<'_>) -> Ref {
        self.ref_reads(p, mutable, n);
        let mut proj = Vec::with_capacity(p.path.len() + 2);
        let root = match p.root {
            Root::Local(l, _) => PlaceRoot::Local(l),
            Root::Global(_, def, ty) => PlaceRoot::Global(def, ty),
            Root::Deref(r, _) => {
                proj.push(Proj::Deref);
                PlaceRoot::Value(r)
            }
        };
        proj.extend(p.path.iter().map(|(idx, _)| Proj::Field(*idx)));
        let word = self.b.place(&TirPlace { root, proj });
        let value = self
            .b
            .emit(Tag::Ref, word, u32::from(mutable), rt, n.index());
        // Projected fields have no single known aggregate construction.
        let cause = if p.path.is_empty() {
            match p.root {
                Root::Local(local, depth) => {
                    if self.subs.last().is_some_and(|sub| sub.depth > depth) {
                        self.origin_scope_floor
                            .and_then(|floor| self.report_origins.local_after(local, floor))
                    } else {
                        self.report_origins.local(local)
                    }
                }
                Root::Deref(reference, _) => self.report_origins.value(reference),
                Root::Global(..) => None,
            }
        } else {
            None
        };
        self.report_origins
            .set_value(value, cause, self.open_trials != 0);
        value
    }

    /// The reads and writes of the locals and top-level binding that the
    /// place `p` starts from, as the reference's former closure form made
    /// them (its `get` read the place, a `&mut`'s `set` replaced it): the
    /// checks of a read, a capture into each open closure the reference
    /// is in, and the local flags. The flags stay as that form left them,
    /// `CAPTURED` and, for a `&mut` to a local, `CAPTURED_ASSIGNED`,
    /// since capture modes, collection copies and the backend's loans read
    /// them (stage 2 moves those decisions into the ownership passes).
    fn ref_reads(&mut self, p: &Place, mutable: bool, n: NodeRef<'_>) {
        let read = |ck: &mut Self, l: LocalId, d: usize| {
            if ck.note_read(l, d, n) {
                ck.add_flags(l, local_flags::CAPTURED);
            }
        };
        match p.root {
            Root::Local(l, d) => {
                read(self, l, d);
                if mutable {
                    self.note_capture_write(l, d);
                    self.add_flags(
                        l,
                        local_flags::CAPTURED
                            | local_flags::CAPTURED_ASSIGNED
                            | local_flags::ASSIGNED,
                    );
                }
            }
            Root::Global(s, _, _) => {
                let _ = self.global_read(s, n);
            }
            // A value root was read when it was evaluated.
            Root::Deref(..) => {}
        }
    }

    /// The identity of the reference `r` as a value of std's
    /// `RefIdentity` (`ty`), what std's `identity_of` returns: the backend
    /// makes it from the reference's address.
    pub(crate) fn ref_identity_value(&mut self, r: Ref, ty: Ty, n: NodeRef<'_>) -> Ref {
        self.b.emit(Tag::RefIdentity, r.0, NONE, ty, n.index())
    }

    /// `r is s` where an operand is a reference (`ref.identity.*`): both
    /// must be references to compatible types; the result compares their
    /// identities.
    pub(crate) fn ref_is(
        &mut self,
        (a, at): (Ref, Ty),
        (c, ct): (Ref, Ty),
        n: NodeRef<'_>,
        rn: NodeRef<'_>,
    ) -> StageResult<Ref> {
        let pool = self.pool();
        let syn = n.index();
        // The caller compares here only when an operand is a reference.
        let (Some((ai, _)), Some((ci, _))) = (self.ref_of(at), self.ref_of(ct)) else {
            let (other, other_ty, ref_ty) = if self.ref_of(at).is_some() {
                (rn, ct, at)
            } else {
                (n, at, ct)
            };
            // An operand of type `never` diverged before the
            // comparison, which is then unreachable.
            if self.infer.resolve(pool, other_ty) == Ty::NEVER {
                return Ok(if self.ref_of(at).is_some() { c } else { a });
            }
            if self.infer.resolve(pool, other_ty) == Ty::POISON {
                return Ok(self.b.emit(Tag::Poison, NONE, NONE, Ty::BOOL, syn));
            }
            // `expr.is.value-operand`: a value has no identity at all.
            if !self.has_identity(other_ty)? {
                let msg = format!(
                    "{} has no identity to compare with `is`",
                    self.show(other_ty)
                );
                self.err(Code::IdentityRequiresReferences, other, &msg);
                return Ok(self.b.emit(Tag::Poison, NONE, NONE, Ty::BOOL, syn));
            }
            let msg = format!(
                "`is` compares the reference {} with {}, which is not a reference; `is` on a reference needs a reference on both sides",
                self.show(ref_ty),
                self.show(other_ty)
            );
            self.err(Code::IncompatibleIdentityOperands, other, &msg);
            return Ok(self.b.emit(Tag::Poison, NONE, NONE, Ty::BOOL, syn));
        };
        let (ai, ci) = (self.resolved(ai), self.resolved(ci));
        let (mut a, mut c) = (a, c);
        if !self.unify_now(ai, ci) {
            // `expr.is.compatible.trait-value`: a reference converts to a
            // trait value reference of a trait its referent implements, and
            // the conversion keeps its place (`expr.is.conversion`), so
            // the converted operand is the one compared.
            if self.erases_into(ai, ci)? {
                a = self.coerce(a, at, ct, n, "`is` operand", ExpectPosition::General);
            } else if self.erases_into(ci, ai)? {
                c = self.coerce(c, ct, at, rn, "`is` operand", ExpectPosition::General);
            } else {
                let msg = format!(
                    "`is` compares {} with {}, which refer to different types",
                    self.show(at),
                    self.show(ct)
                );
                self.err(Code::IncompatibleIdentityOperands, rn, &msg);
            }
        }
        // The backend compares the identity fields of the two `Ref`s
        // (`crates/hd_wasm/DESIGN.md` §15.2, "References"), so a generic
        // `is` over `T < AnyRef` compares places too.
        Ok(self.b.emit(Tag::Is, a.0, c.0, Ty::BOOL, syn))
    }

    /// `*e` as a value (`ref.deref.read`): the whole referenced value, a
    /// copy.
    pub(crate) fn deref_expr(&mut self, n: NodeRef<'_>) -> StageResult<(Ref, Ty)> {
        let [e] = n.parts();
        let (r, t) = self.expr(e, None)?;
        if self.dyn_ref_of(t).is_some() {
            self.err(
                Code::TraitUsedAsType,
                n,
                "a trait value referent cannot be read as a bare value",
            );
            return Ok(self.poison(n));
        }
        let Some(_) = self.ref_of(t) else {
            self.not_a_reference(t, e);
            return Ok(self.poison(n));
        };
        let (v, vt) = self.emit_deref(r, t, n.index());
        Ok((v, vt))
    }

    /// `*e = v` and `*e op= v` (`ref.deref.write`): replaces the value the
    /// reference `e` refers to.
    pub(crate) fn deref_assign(
        &mut self,
        lhs: NodeRef<'_>,
        rhs: NodeRef<'_>,
        compound: Option<TokenKind>,
        s: NodeRef<'_>,
    ) -> StageResult<()> {
        let [e] = lhs.parts();
        let (r, t) = self.expr(e, None)?;
        let Some((inner, mutable)) = self.ref_of(t) else {
            self.not_a_reference(t, e);
            return Ok(());
        };
        if !mutable {
            let msg = format!(
                "this writes through a read-only reference {}; take the reference with `&mut` to write through it",
                self.show(t)
            );
            self.err(Code::NotWritable, lhs, &msg);
            return Ok(());
        }
        // `trait.dyn.ref.no-store`: what a trait value reference refers to
        // has a type it does not know, so no whole value replaces it.
        if self.dyn_ref_of(t).is_some() {
            self.expr(rhs, None)?;
            let msg = format!(
                "this replaces the whole value behind a trait value reference {}, whose type the reference does not know; change it through a `&mut self` method instead",
                self.show(t)
            );
            self.err(Code::TypeMismatch, lhs, &msg);
            return Ok(());
        }
        // A store through the reference takes the referent's type
        // (`ref.read.type`).
        let want = self.deref_ty(inner);
        let v = match compound {
            None => {
                let (vr, vt) = self.stored_expr(rhs, Some(want), "through this reference")?;
                self.coerce(vr, vt, want, rhs, "assignment", ExpectPosition::General)
            }
            Some(k) => {
                let (cur, _) = self.emit_deref(r, t, lhs.index());
                let cur = self.retype(cur, inner, lhs.index());
                self.compound(k, cur, inner, rhs, s)?
            }
        };
        self.emit_ref_store(r, t, v, s.index());
        Ok(())
    }

    /// Checked facts for a written `let mut` binding.
    pub(crate) fn binding_mutability(
        &self,
        local: LocalId,
        pattern: NodeIdx,
        kind: Option<LetMutKind>,
    ) -> crate::comparison::Mutability {
        crate::comparison::Mutability {
            primitive: kind == Some(LetMutKind::Primitive),
            address_taken: self.ref_taken.contains(local),
            pattern,
        }
    }

    /// Readies the finished body's references for the backend, which reads
    /// each reference type's kind as written (`ref.type.kind-distinct`) and
    /// no function type's dependency map (`Types::erase_fn_deps`).
    ///
    /// A `Ref` that makes a local reference, `&T` or `&mut T`, also keeps
    /// its kind as `ref_word::LOCAL`, which says where the local it refers
    /// to may live.
    ///
    /// Every reference keeps the kind its declaration writes, an
    /// implementation's target included: an impl on `*T` serves only `*T`
    /// (`ref.type.kind-impl`).
    pub(crate) fn lower_body_refs(&mut self) {
        let pool = self.pool();
        let b = self.b.body_mut();
        for i in 0..b.tags.len() {
            if b.tags[i] == hd_tir::ir::Tag::Ref
                && matches!(
                    pool.get(b.ty[i]),
                    hd_types::TyData::Ref { counted: false, .. }
                )
            {
                b.data[i][1] |= hd_tir::ir::ref_word::LOCAL;
            }
        }
        // ruled out: ref.box.object; no expression makes a counted
        // reference to an interior place.
        #[cfg(debug_assertions)]
        debug_assert!(
            counted_refs_are_whole(pool, b),
            "a counted reference to an interior place"
        );
        // A counted value stored in a local reference's local, or a
        // block's value, lends itself with no conversion
        // (`ref.convert.lend`): it takes the local reference's type, so
        // that the two kinds agree there (invariant 4).
        for i in 0..b.tags.len() {
            let [a, v] = b.data[i];
            let want = match b.tags[i] {
                hd_tir::ir::Tag::Store if a & hd_tir::ir::place::BARE_LOCAL != 0 => b
                    .local_ty
                    .get((a & !hd_tir::ir::place::BARE_LOCAL) as usize)
                    .copied(),
                hd_tir::ir::Tag::Break if v != hd_tir::ir::NONE => b
                    .label_inst
                    .get(a as usize)
                    .and_then(|&t| b.ty.get(t as usize).copied()),
                _ => None,
            };
            if let Some(want) = want
                && v & Ref::CONST_BIT == 0
                && let Some(&got) = b.ty.get(v as usize)
                && got != want
                && crate::local_refs::lends(pool, got, want, 1)
            {
                b.ty[v as usize] = want;
            }
        }
        hd_tir::ir::map_body_types(self.b.body_mut(), &|t| pool.erase_fn_deps(t), &|l| {
            pool.erase_fn_deps_list(l)
        });
    }
}

/// Whether `e` is a constant literal, through parentheses
/// (`ref.static.literal`).
fn is_literal(mut e: NodeRef<'_>) -> bool {
    while e.kind() == SyntaxKind::ParenExpr {
        let [inner] = e.parts();
        e = inner;
    }
    matches!(e.kind(), SyntaxKind::LiteralExpr | SyntaxKind::StringExpr)
}

/// Whether every counted `Ref` of `b` refers to a whole object
/// (`ref.box.object`): a local's or a value's own storage, or what a
/// counted reference refers to. The checker makes a counted one only for
/// such a place, so the backend counts it as a payload start (§23.30).
#[cfg(debug_assertions)]
fn counted_refs_are_whole(pool: hd_types::Types<'_>, b: &hd_tir::ir::Body) -> bool {
    let counted = |t: Ty| matches!(pool.get(t), TyData::Ref { counted: true, .. });
    (0..b.tags.len()).all(|i| {
        b.tags[i] != Tag::Ref
            || !counted(b.ty[i])
            || b.decode_place(b.data[i][0])
                .is_some_and(|p| match (p.root, &p.proj[..]) {
                    (PlaceRoot::Local(_) | PlaceRoot::Value(_), []) => true,
                    (PlaceRoot::Local(l), [Proj::Deref]) => counted(b.local_ty[l.idx()]),
                    (PlaceRoot::Value(v), [Proj::Deref]) => {
                        v.as_inst().is_some_and(|v| counted(b.ty[v.0 as usize]))
                    }
                    _ => false,
                })
    })
}
