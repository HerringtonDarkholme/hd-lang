//! The bodies of the implementations `@error` generates (spec 14 "Error
//! Derivation"; `crates/hd_mono/DESIGN.md` §13.14). Header lowering declares the heads
//! (`hd_resolve::error_type`); each body here is checked as ordinary code
//! of the error type's module, so a message is type-checked in its
//! variant's scope (`annot.error.message.checked`). A cause member's type
//! must implement `Error`, checked as a bound before its conversion to
//! `dyn Error` (`annot.error.cause.type`); a transparent member's, by
//! the `Error.cause` call on it (`annot.error.transparent.type`).
//!
//! - `Display::to_string` matches the variant and evaluates its message
//!   with the members it interpolates bound by name; a transparent
//!   variant calls its member's `to_string`; a variant without a message
//!   is its name (`annot.error.message.*`, `annot.error.transparent.display`).
//! - `Error::cause` returns the `@from` or `@source` member as a
//!   `dyn Error`, an optional one only when present, a transparent
//!   member's own `cause`, or `.None` (`annot.error.cause.*`,
//!   `annot.error.transparent.source`).
//! - `From[P]::from` builds the variant or data value holding the payload
//!   (`annot.error.from.generate`, `annot.error.from.data`).
//!
//! The method's parameter is never bound to a name, so `$self` in a
//! message names nothing (`annot.error.message.no-self`).

use hd_base::HashMap;

use hd_base::{DefId, LocalId, NotImplemented, Stage, StageResult, Symbol};
use hd_diag::DiagBuf;
use hd_resolve::error_type::{ErrorShape, Generated, Message, interpolated, label};
use hd_resolve::{Field, FnSig, ItemData};
use hd_syntax::NodeRef;
use hd_tir::Body;
use hd_tir::ir::ReadMode;
use hd_tir::ir::{BodyKind, NONE, Ref, Tag, local_flags};
use hd_types::solver::TraitRef;
use hd_types::{ParamRef, RowId, Ty, TyData, TyList};

use crate::body::{BodyCx, Ck, ExpectPosition, is_out_of_fuel, new_ck, too_complex};
use crate::ported::Part;

/// The error type a body is generated for.
pub(crate) struct Target<'s, 't> {
    pub(crate) ty: DefId,
    pub(crate) shape: &'s ErrorShape<'t>,
    /// Each variant's members over the type's parameters.
    pub(crate) fields: Vec<Vec<Field>>,
    /// Each enum variant's name and item (whose shared data globals it reads).
    pub(crate) variants: Vec<(Symbol, DefId)>,
    /// The enum's named shared fields (`annot.error.message.shared`).
    pub(crate) shared: Vec<Field>,
}

/// The bodies of every implementation `@error` generates for the data type
/// or enum `ty` with the error shape `shape`.
pub fn error_bodies(
    cx: &BodyCx<'_>,
    ty: DefId,
    shape: &ErrorShape<'_>,
    diags: &mut DiagBuf,
) -> StageResult<Vec<Body>> {
    let names = &cx.names;
    let item = cx
        .lookup
        .item(ty)
        .ok_or_else(|| invalid_error_metadata("resolved @error target"))?;
    let fields = hd_resolve::error_type::fields(&item.data)
        .into_iter()
        .map(<[Field]>::to_vec)
        .collect();
    let (variants, shared) = match &item.data {
        ItemData::Enum {
            shared, variants, ..
        } => (
            variants.iter().map(|v| (v.name, v.def)).collect(),
            // Unnamed shared data is not in scope
            // (`annot.error.message.shared-unnamed`).
            shared
                .iter()
                .filter(|f| !names.text(f.name).starts_with(|c: char| c.is_ascii_digit()))
                .cloned()
                .collect(),
        ),
        _ => (vec![(item.name, ty)], Vec::new()),
    };
    let target = Target {
        ty,
        shape,
        fields,
        variants,
        shared,
    };
    let mut out = Vec::new();
    for g in shape.generated() {
        let def = g.def(names, ty);
        // A `@from` of a bare type parameter has no implementation, and an
        // `Error` without a cause no `cause`.
        let Some(ItemData::Impl { methods, .. }) = cx.lookup.item(def).map(|i| &i.data) else {
            continue;
        };
        let Some(&(_, method)) = methods.first() else {
            continue;
        };
        let Some(sig) = cx.lookup.item(method).and_then(|i| i.sig()).cloned() else {
            continue;
        };
        let part = match g {
            Generated::Display => Part::ErrorMessage,
            Generated::Error => Part::ErrorCause,
            Generated::From { .. } => Part::ErrorFrom,
        };
        out.push(match crate::ported::generated(cx, method, part, diags)? {
            Some(body) => body,
            None => target.body(cx, g, def, method, &sig, diags)?,
        });
    }
    Ok(out)
}

impl Target<'_, '_> {
    /// The body of `g`'s method `method`, of the implementation `def`.
    /// Fuel exhaustion is reported on the annotated type, as for a
    /// written item's body (`fn.limit.complexity.error`).
    fn body(
        &self,
        cx: &BodyCx<'_>,
        g: Generated,
        def: DefId,
        method: DefId,
        sig: &FnSig,
        diags: &mut DiagBuf,
    ) -> StageResult<Body> {
        match self.body_steps(cx, g, def, method, sig, diags) {
            Err(e) if is_out_of_fuel(&e) => {
                too_complex(cx, (method, BodyKind::Fn), self.shape.line, diags)
            }
            result => result,
        }
    }

    fn body_steps(
        &self,
        cx: &BodyCx<'_>,
        g: Generated,
        def: DefId,
        method: DefId,
        sig: &FnSig,
        diags: &mut DiagBuf,
    ) -> StageResult<Body> {
        let local = hd_types::LocalPool::new();
        let mut ck = new_ck(
            cx,
            &local,
            method,
            method,
            BodyKind::Fn,
            (sig.ret, RowId::EMPTY),
            diags,
        );
        let at = self.shape.line;
        // Each generated method is a std trait method with a receiver.
        let (pname, pty) = sig.params[0];
        let blk = ck.b.open_block();
        let p = ck.b.local(pty, pname, local_flags::PARAM, at.index());
        // `Display.to_string` and `Error.source` take `&self`; the arms
        // read the members in the place it refers to, so a member that is
        // not copied is lent, never copied out with its value.
        // The members' types over the implementation's own parameters.
        let own = |t: Ty| {
            cx.names.pool.subst(t, &|q: ParamRef| {
                (q.owner == self.ty).then(|| {
                    cx.names.pool.intern_ty(&TyData::Param(ParamRef {
                        owner: def,
                        index: q.index,
                    }))
                })
            })
        };
        let ret = sig.ret;
        let tail = match g {
            Generated::Display => {
                let arms: Vec<usize> = (0..self.shape.variants.len()).collect();
                self.dispatch(&mut ck, (p, pty), ret, &arms, &mut |me, ck, vi| {
                    me.display_arm(ck, (p, pty), vi, &own)
                })?
            }
            Generated::Error => {
                // The variants with a cause each test their tag; every other
                // variant shares one `.None` arm.
                let n = self.shape.variants.len();
                let mut arms: Vec<usize> = (0..n).filter(|vi| self.has_cause(*vi)).collect();
                if let Some(rest) = (0..n).find(|vi| !self.has_cause(*vi)) {
                    arms.push(rest);
                }
                self.dispatch(&mut ck, (p, pty), ret, &arms, &mut |me, ck, vi| {
                    me.cause_arm(ck, (p, pty), vi, ret, &own)
                })?
            }
            Generated::From { variant, .. } => {
                let v = ck.b.get(p, ReadMode::Use, pty, at.index());
                let rec = ck.b.refs_record(&[v]);
                if self.shape.is_enum {
                    let index = u32::try_from(variant).unwrap_or(u32::MAX);
                    ck.b.emit(Tag::NewVariant, index, rec, ret, at.index())
                } else {
                    ck.b.emit(Tag::NewStruct, NONE, rec, ret, at.index())
                }
            }
        };
        let root = ck.b.close_block(blk, Some(tail), ret, at.index());
        ck.finish_body(root)
    }

    /// The arms of `arms`, chosen by the value's tag: each but the last
    /// tests its variant, and the last is every other variant. A data type
    /// is its one arm.
    fn dispatch(
        &self,
        ck: &mut Ck<'_, '_>,
        p: (LocalId, Ty),
        ret: Ty,
        arms: &[usize],
        arm: &mut dyn FnMut(&Self, &mut Ck<'_, '_>, usize) -> StageResult<Ref>,
    ) -> StageResult<Ref> {
        let Some((&last, tested)) = arms.split_last() else {
            let at = self.shape.line.index();
            return Ok(ck.b.emit(Tag::Unreachable, NONE, NONE, Ty::NEVER, at));
        };
        let Some((&k, remaining)) = tested.split_first() else {
            return arm(self, ck, last);
        };
        let at = self.shape.variants[k].node.index();
        let tb = ck.b.open_block();
        let t = arm(self, ck, k)?;
        let then = ck.b.close_block(tb, Some(t), ret, at);
        let eb = ck.b.open_block();
        let mut others = remaining.to_vec();
        others.push(last);
        let e = self.dispatch(ck, p, ret, &others, arm)?;
        let other = ck.b.close_block(eb, Some(e), ret, at);
        // The value the receiver is, or refers to for `&self`, read whole
        // for its tag.
        let r = ck.b.get(p.0, ReadMode::Use, p.1, at);
        let v = ck.emit_deref(r, p.1, at).0;
        let index = u32::try_from(k).unwrap_or(u32::MAX);
        let rec = ck.b.refs_record(&[Ref(index), then, other]);
        Ok(ck.b.emit(Tag::SwitchTag, v.0, rec, ret, at))
    }

    /// Whether variant `vi` has a cause: a cause member, or a transparent
    /// member's own.
    fn has_cause(&self, vi: usize) -> bool {
        let v = &self.shape.variants[vi];
        self.members(vi).is_some()
            && (matches!(v.message, Message::Transparent) || v.cause().is_some())
    }

    /// Member `j` of variant `vi` read from the value in `p`.
    /// The place of member `j` of variant `vi` in the receiver `p`, or in
    /// the value it refers to.
    fn member_place(&self, ck: &mut Ck<'_, '_>, p: (LocalId, Ty), vi: usize, j: usize) -> u32 {
        self.member_place_then(ck, p, (vi, j), &[])
    }

    /// The place of member `j` of variant `vi`, then the projections
    /// `then` inside it.
    fn member_place_then(
        &self,
        ck: &mut Ck<'_, '_>,
        (p, pty): (LocalId, Ty),
        (vi, j): (usize, usize),
        then: &[hd_tir::ir::Proj],
    ) -> u32 {
        use hd_tir::ir::{Place, PlaceRoot, Proj};
        let mut proj = Vec::new();
        if ck.ref_of(pty).is_some() {
            proj.push(Proj::Deref);
        }
        if self.shape.is_enum {
            proj.push(Proj::Variant(u32::try_from(vi).unwrap_or(u32::MAX)));
        }
        proj.push(Proj::Field(u32::try_from(j).unwrap_or(u32::MAX)));
        proj.extend_from_slice(then);
        ck.b.place(&Place {
            root: PlaceRoot::Local(p),
            proj,
        })
    }

    /// Member `j` of variant `vi`, of type `t`, read out of its place.
    fn read(&self, ck: &mut Ck<'_, '_>, p: (LocalId, Ty), vi: usize, j: usize, t: Ty) -> Ref {
        let at = self.shape.variants[vi].members[j].node.index();
        let word = self.member_place(ck, p, vi, j);
        ck.b.emit(Tag::Read, word, ReadMode::Use as u32, t, at)
    }

    /// A shared reference to member `j` of variant `vi`, of type `t`.
    fn lend(&self, ck: &mut Ck<'_, '_>, p: (LocalId, Ty), vi: usize, j: usize, t: Ty) -> (Ref, Ty) {
        let at = self.shape.variants[vi].members[j].node.index();
        let word = self.member_place(ck, p, vi, j);
        let rt = ck.ref_ty(t, false, false);
        let r =
            ck.b.emit(Tag::Ref, word, hd_tir::ir::ref_word::LOCAL, rt, at);
        (r, rt)
    }

    /// The member types of variant `vi`, when its members line up with its
    /// declaration.
    fn members(&self, vi: usize) -> Option<&[Field]> {
        let fs = self.fields.get(vi)?;
        (fs.len() == self.shape.variants[vi].members.len()).then_some(fs.as_slice())
    }

    /// The text of variant `vi` (`annot.error.message.*`,
    /// `annot.error.transparent.display`).
    fn display_arm(
        &self,
        ck: &mut Ck<'_, '_>,
        p: (LocalId, Ty),
        vi: usize,
        own: &dyn Fn(Ty) -> Ty,
    ) -> StageResult<Ref> {
        let v = &self.shape.variants[vi];
        let cx = ck.cx;
        let names = &cx.names;
        match (v.message, self.members(vi)) {
            (Message::Text(msg), Some(fs)) => {
                // The members and shared fields the message names, bound by
                // name (`annot.error.message.scope`).
                let used = interpolated(&cx.src, msg);
                let mut scope = HashMap::default();
                for (j, f) in fs.iter().enumerate() {
                    let name = label(names, f);
                    if !used.contains(&name) {
                        continue;
                    }
                    // A member that is not copied is lent: the message
                    // reads it through `&` (`annot.error.message.scope`).
                    let t = own(f.ty);
                    let (r, t) = if ck.copies(t) {
                        (self.read(ck, p, vi, j, t), t)
                    } else {
                        self.lend(ck, p, vi, j, t)
                    };
                    let sym = names.syms.intern(&name);
                    let at = v.members[j].node.index();
                    let l = ck.b.local(t, sym, local_flags::ASSIGNED, at);
                    ck.set_local(l, r, at);
                    scope.insert(sym, l);
                }
                if self.shape.is_enum
                    && let Some(&(_, vdef)) = self.variants.get(vi)
                {
                    for f in &self.shared {
                        let name = names.text(f.name).to_owned();
                        if !used.contains(&name) || scope.contains_key(&f.name) {
                            continue;
                        }
                        let g = crate::init::shared_global(names, vdef, &name);
                        let r = ck.b.read_global(g, ReadMode::Use, f.ty, msg.index());
                        let l = ck.b.local(f.ty, f.name, local_flags::ASSIGNED, msg.index());
                        ck.set_local(l, r, msg.index());
                        scope.insert(f.name, l);
                    }
                }
                ck.scopes.push(scope);
                let checked = ck.expr(msg, Some(Ty::STRING));
                ck.scopes.pop();
                let (r, t) = checked?;
                Ok(ck.coerce(
                    r,
                    t,
                    Ty::STRING,
                    msg,
                    "an error message",
                    ExpectPosition::General,
                ))
            }
            (Message::Transparent, Some([f])) => {
                let node = v.members[0].node;
                let t = own(f.ty);
                let (r, _) = self.lend(ck, p, vi, 0, t);
                let display = names.known.display;
                Ok(ck.trait_call_args(display, "to_string", r, t, &[], node)?.0)
            }
            _ => {
                let name = self
                    .variants
                    .get(vi)
                    .map_or("", |(s, _)| names.text(*s))
                    .to_owned();
                Ok(ck.b.const_str(&name))
            }
        }
    }

    /// The cause of variant `vi`, of type `ret` (`dyn Error?`)
    /// (`annot.error.cause.*`, `annot.error.transparent.source`).
    pub(crate) fn cause_arm(
        &self,
        ck: &mut Ck<'_, '_>,
        p: (LocalId, Ty),
        vi: usize,
        ret: Ty,
        own: &dyn Fn(Ty) -> Ty,
    ) -> StageResult<Ref> {
        let v = &self.shape.variants[vi];
        let no_cause = |ck: &mut Ck<'_, '_>, at: NodeRef<'_>| {
            let rec = ck.b.refs_record(&[]);
            ck.b.emit(Tag::NewVariant, 0, rec, ret, at.index())
        };
        let Some(fs) = self.members(vi) else {
            return Ok(no_cause(ck, v.node));
        };
        let pool = ck.cx.names.pool;
        let option = ck.cx.names.known.option;
        let erased = source_payload(ck.cx, ret)?;
        if let (Message::Transparent, [f]) = (v.message, fs) {
            let node = v.members[0].node;
            let t = own(f.ty);
            let (r, _) = self.lend(ck, p, vi, 0, t);
            let error = ck.cx.names.known.error;
            let (c, ct) = ck.trait_call_args(error, "source", r, t, &[], node)?;
            return Ok(ck.coerce(c, ct, ret, node, "a cause", ExpectPosition::General));
        }
        let Some(c) = v.cause() else {
            return Ok(no_cause(ck, v.node));
        };
        let node = v.members[c].node;
        let t = own(fs[c].ty);
        // `annot.error.cause.type`: the cause member's type implements
        // `Error`, an unmet bound like any other; with the bound unmet
        // the member has no conversion to check.
        let cause_ty = pool.sole_arg(t, option).unwrap_or(t);
        let before = ck.diags.len();
        let tref = TraitRef {
            trait_: ck.cx.names.known.error,
            self_ty: cause_ty,
            args: TyList::EMPTY,
        };
        ck.require_ref(tref, node)?;
        if ck.diags.len() > before {
            return Ok(no_cause(ck, node));
        }
        // `Error.source` borrows its result from `&self`
        // (`trait.error.reference-source`): the cause is lent in place,
        // never copied or moved out of the error.
        // An optional `@source` gives a cause only when present
        // (`annot.error.cause.optional`): the tag is tested where the
        // member lies, and the payload lent from there.
        if let Some(inner) = pool.sole_arg(t, option) {
            use hd_tir::ir::Proj;
            let r = self.read(ck, p, vi, c, t);
            let tb = ck.b.open_block();
            let word = self.member_place_then(ck, p, (vi, c), &[Proj::Variant(1), Proj::Field(0)]);
            let rt = ck.ref_ty(inner, false, false);
            let u = ck.b.emit(
                Tag::Ref,
                word,
                hd_tir::ir::ref_word::LOCAL,
                rt,
                node.index(),
            );
            let d = ck.coerce(u, rt, erased, node, "a cause", ExpectPosition::General);
            let s = ck.coerce(d, erased, ret, node, "a cause", ExpectPosition::General);
            let then = ck.b.close_block(tb, Some(s), ret, node.index());
            let eb = ck.b.open_block();
            let n = no_cause(ck, node);
            let other = ck.b.close_block(eb, Some(n), ret, node.index());
            let rec = ck.b.refs_record(&[Ref(1), then, other]);
            return Ok(ck.b.emit(Tag::SwitchTag, r.0, rec, ret, node.index()));
        }
        let (r, rt) = self.lend(ck, p, vi, c, t);
        let d = ck.coerce(r, rt, erased, node, "a cause", ExpectPosition::General);
        Ok(ck.coerce(d, erased, ret, node, "a cause", ExpectPosition::General))
    }
}

/// The exact payload of std's optional `Error.source` result.
pub(crate) fn source_payload(cx: &BodyCx<'_>, ret: Ty) -> StageResult<Ty> {
    cx.names
        .pool
        .sole_arg(ret, cx.names.known.option)
        .ok_or_else(|| invalid_error_metadata("optional Error.source result"))
}

#[cold]
fn invalid_error_metadata(needed: &str) -> NotImplemented {
    NotImplemented::bug(Stage::Body, format!("error derivation requires {needed}"))
}
