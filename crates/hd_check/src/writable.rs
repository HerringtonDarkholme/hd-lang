//! Why a change may not write a place: the one report behind the
//! `not-writable`, `non-reassignable-binding` and
//! `non-reassignable-parameter-binding` diagnostics of `&mut`, a `&mut
//! self` call, a field write, a collection change and an `FnMut` call
//! (#2667). The change ([`Use`]) picks the sentence; what blocks it
//! ([`Unwritable`]) and how the binding was declared pick the clause, the
//! code and the fix-it.

use hd_base::{LocalId, NodeIdx, Symbol};
use hd_diag::{Code, FixSafety};
use hd_syntax::{NodeRef, SyntaxKind, TokenKind};
use hd_tir::ir::local_flags;
use hd_types::Ty;

use crate::body::Ck;
use crate::refs::{Place, Root};

/// The change that needs a writable place.
#[derive(Clone, Copy)]
pub(crate) enum Use<'s> {
    /// `&mut` of a place (`ref.place.writable`).
    Ref,
    /// A call of the `&mut self` method of this name
    /// (`fn.method.auto-address.place-writable`).
    Receiver(&'s str),
    /// A write to a struct field (`types.value.write.let`).
    FieldWrite,
    /// A change, named by the text, to a collection of the type
    /// (`types.coll.writable`).
    Coll(&'s str, Ty),
    /// A call of an `FnMut` value (`fn.trait.mut.call`).
    FnMutCall,
}

/// What keeps a change from writing a place.
#[derive(Clone, Copy)]
pub(crate) enum Unwritable {
    /// The local is not writable, and the change is to its own value.
    Local(LocalId),
    /// The change is to a value inside the local, which is not writable.
    Inside(LocalId),
    /// A top-level binding that is not `let mut`; `true` for one bound
    /// with `:=`.
    Global(Symbol, bool),
    /// The place is reached through a read-only reference of this type.
    ReadOnlyRef(Ty),
    /// The value is no variable or field of one.
    NotAPlace,
}

/// How the blocked binding was declared.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    SelfParam,
    Param,
    /// A `:=` or `using` binding, which never changes.
    Short,
    Let,
}

/// A blocked local's declaration, for its fix-it.
struct Decl {
    short: bool,
    using: bool,
    param: bool,
    syn: NodeIdx,
}

const FN_MUT_NOT_A_PLACE: &str = "calling an `FnMut` value may change it, so the callee must be writable: a `let mut` binding, a `mut` parameter, or a field reached through `&mut`";

impl Ck<'_, '_> {
    /// Whether the change `use_` may write the place `p`, which `at`
    /// names; reports why not otherwise. A collection element is a
    /// place of a writable collection (`types.coll.element-place`,
    /// `ref.elem.writable`).
    pub(crate) fn place_writable(&mut self, p: &Place, use_: Use<'_>, at: NodeRef<'_>) -> bool {
        let why = match p.root {
            Root::Local(l, _) if self.mut_locals.contains(l) => {
                // A field write notes its parameter write where it stores.
                if matches!(use_, Use::Receiver(_)) {
                    self.note_param_write(l, at.index());
                }
                return true;
            }
            Root::Local(l, _) => Unwritable::Local(l),
            Root::Global(s, ..) => {
                let g = self.global_binding(s);
                if g.is_some_and(|g| g.mutable) || g.is_none() && matches!(use_, Use::FieldWrite) {
                    return true;
                }
                // A `&mut self` call names any top-level binding as not
                // `let mut`, an imported one too.
                if matches!(use_, Use::Receiver(_)) {
                    Unwritable::Global(s, false)
                } else if self.imported_write(s, at) {
                    return false;
                } else {
                    Unwritable::Global(s, g.is_some_and(|g| g.short))
                }
            }
            // `ref.write.field`: through `&mut` only.
            Root::Deref(_, rt) if self.ref_of(rt).is_some_and(|(_, m)| m) => return true,
            Root::Deref(_, rt) => Unwritable::ReadOnlyRef(rt),
            // A write names no pinned element (`PlaceUse::Write`).
            Root::Elem(..) if matches!(use_, Use::FieldWrite) => return true,
            Root::Slot(list, _, lt, e) if matches!(use_, Use::FieldWrite) => {
                let index = self.cx.src.parse.tree.node(e);
                let list_node = index.children().next().unwrap_or(index);
                return self.coll_change(list, lt, "this field write", list_node);
            }
            Root::Elem(list, _, lt) | Root::Slot(list, _, lt, _) => {
                let what = match use_ {
                    Use::Ref => "a `&mut` element reference",
                    _ => "this call",
                };
                return self.coll_change(list, lt, what, at);
            }
        };
        self.why_unwritable(why, use_, at);
        false
    }

    /// Reports that the change `use_` at `at` may not write, because of
    /// `why`, with the fix-it that makes a blocked local writable.
    pub(crate) fn why_unwritable(&mut self, why: Unwritable, use_: Use<'_>, at: NodeRef<'_>) {
        let (name, kind, decl) = match why {
            Unwritable::Local(l) | Unwritable::Inside(l) => {
                let body = self.b.body_mut();
                let (sym, flags, syn) = (
                    body.local_name[l.idx()],
                    body.local_flags[l.idx()],
                    body.local_syn[l.idx()],
                );
                let name = self.cx.names.text(sym).to_owned();
                let decl = Decl {
                    short: flags & local_flags::SHORT != 0,
                    using: self.using_locals.contains(l),
                    param: flags & local_flags::PARAM != 0,
                    syn,
                };
                let kind = match () {
                    () if decl.param && name == "self" => Kind::SelfParam,
                    () if decl.param => Kind::Param,
                    () if decl.short || decl.using => Kind::Short,
                    () => Kind::Let,
                };
                (name, kind, Some(decl))
            }
            Unwritable::Global(s, short) => {
                let kind = if short { Kind::Short } else { Kind::Let };
                (self.cx.names.text(s).to_owned(), kind, None)
            }
            Unwritable::ReadOnlyRef(_) | Unwritable::NotAPlace => (String::new(), Kind::Let, None),
        };
        let (code, msg) = self.unwritable_sentence(why, use_, &name, kind);
        self.err(code, at, &msg);
        if let Some(decl) = decl {
            self.unwritable_fix(use_, &name, &decl);
        }
    }

    /// The code and sentence of [`Ck::why_unwritable`]. `b` names the
    /// blocked binding, declared as `kind`. `Inside` and `NotAPlace` come
    /// from collection changes and `FnMut` calls only.
    fn unwritable_sentence(
        &mut self,
        why: Unwritable,
        use_: Use<'_>,
        b: &str,
        kind: Kind,
    ) -> (Code, String) {
        // `&mut` and a field write name a binding that never changes by
        // its own code (`ref.place.not-writable.*`,
        // `types.value.write.plain-param`).
        let code = match kind {
            _ if !matches!(use_, Use::Ref | Use::FieldWrite) => Code::NotWritable,
            Kind::SelfParam | Kind::Param => Code::NonReassignableParameterBinding,
            Kind::Short => Code::NonReassignableBinding,
            Kind::Let => Code::NotWritable,
        };
        let field = matches!(use_, Use::FieldWrite);
        // The opening that the binding's clause follows.
        let lead = match use_ {
            Use::Ref => "`&mut` needs a writable place, but ".to_owned(),
            Use::Receiver(m) => {
                format!("`{m}` takes `&mut self`, which changes `{b}` in place, but ")
            }
            Use::Coll(what, _) => format!("{what} changes `{b}` in place, but "),
            Use::FieldWrite | Use::FnMutCall => String::new(),
        };
        let fn_mut = "may change it, since its value may change a capture, but";
        let msg = match (use_, why, kind) {
            (Use::FnMutCall, Unwritable::Local(_), Kind::SelfParam | Kind::Param) => {
                format!("calling `{b}` {fn_mut} `{b}` is not writable; write `mut {b}`")
            }
            (Use::FnMutCall, Unwritable::Local(_), _) => {
                format!("calling `{b}` {fn_mut} `{b}` is not writable; bind it with `let mut {b}`")
            }
            (Use::FnMutCall, ..) => FN_MUT_NOT_A_PLACE.to_owned(),
            (Use::Receiver(m), Unwritable::ReadOnlyRef(rt), _) => format!(
                "`{m}` takes `&mut self`, but the receiver is reached through a read-only reference {}; take it with `&mut`",
                self.show(rt)
            ),
            (_, Unwritable::ReadOnlyRef(rt), _) => {
                let who = match use_ {
                    Use::Ref => "`&mut` refers".to_owned(),
                    Use::Coll(what, ct) => format!("{what} changes this {}", self.show(ct)),
                    _ => "this writes".to_owned(),
                };
                format!(
                    "{who} through a read-only reference {}; take the reference with `&mut` to write through it",
                    self.show(rt)
                )
            }
            (Use::Coll(what, ct), Unwritable::NotAPlace, _) => format!(
                "{what} changes this {} in place, but it is not a variable or a field of one; bind it with `let mut` first",
                self.show(ct)
            ),
            (Use::Coll(what, ct), Unwritable::Inside(_), _) => format!(
                "{what} changes a {} inside `{b}`, but `{b}` is not writable; bind it with `let mut`",
                self.show(ct)
            ),
            (Use::Coll(what, _), _, Kind::SelfParam) => format!(
                "{what} changes `self`, which is this method's own read-only copy; take `&mut self` to change the caller's value"
            ),
            (Use::Coll(what, _), _, Kind::Param) => format!(
                "{what} changes parameter `{b}`, which is the function's own copy and never changes; write `mut {b}`"
            ),
            (Use::Receiver(m), _, Kind::SelfParam) => format!(
                "`{m}` takes `&mut self`, but this method's `self` is its own read-only copy; take `&mut self` to change the caller's value"
            ),
            (_, _, Kind::SelfParam) if field => "`self` is the method's own read-only copy of the receiver; take `&mut self` to change the caller's value".to_owned(),
            (_, _, Kind::SelfParam) => "`&mut self` needs a writable receiver, but `self` is the method's own copy, which never changes".to_owned(),
            (_, _, Kind::Param) => {
                let to = if matches!(use_, Use::Receiver(_)) { "" } else { " to change the copy" };
                format!(
                    "{lead}parameter `{b}` is the function's own copy, which never changes; write `mut {b}`{to}"
                )
            }
            (_, _, Kind::Let) if field => format!(
                "`{b}` is not `let mut`, so it may only be reassigned as a whole; bind it with `let mut` to change a field"
            ),
            (_, _, Kind::Short | Kind::Let) => {
                let state = if kind == Kind::Short { "never changes" } else { "is not `let mut`" };
                let to = if field { " to change a field" } else { "" };
                format!("{lead}`{b}` {state}; bind it with `let mut`{to}")
            }
        };
        (code, msg)
    }

    /// The fix-it that makes the blocked local `name` writable. `&mut`
    /// and a field write leave a `:=` binding to the author, who may want
    /// a copy (`ref.place.not-writable.fix`); a `using` binding takes
    /// none.
    fn unwritable_fix(&mut self, use_: Use<'_>, name: &str, d: &Decl) {
        match use_ {
            Use::Ref if !d.short && !d.using => self.mark_mut_fix(name, d.syn),
            // `fn.method.self-struct-write`: the fix takes `&mut self`.
            Use::FieldWrite if !d.short && !d.using => {
                self.writable_binding_fix(name, false, d.param, d.syn);
            }
            Use::Receiver(_) | Use::Coll(..) if !d.using => {
                self.writable_binding_fix(name, d.short, d.param, d.syn);
            }
            Use::FnMutCall => {
                // A closure initializer's own name is declared at the
                // closure (`names.scope.recursive-closure`); its pattern
                // is the binding's.
                let tree = &self.cx.src.parse.tree;
                let syn = match tree.node(d.syn).kind() {
                    SyntaxKind::ClosureExpr => tree.parent(d.syn).map_or(d.syn, |at| {
                        crate::pat::binding_parts(tree.node(at)).0.index()
                    }),
                    _ => d.syn,
                };
                self.writable_binding_fix(name, d.short, d.param, syn);
            }
            // A `using` binding, and a `:=` one under `&mut` or a field
            // write, take no fix-it (`ref.place.not-writable.fix`).
            Use::Ref | Use::FieldWrite | Use::Receiver(_) | Use::Coll(..) => {}
        }
    }

    /// `&mut`'s fix-it: `let x` becomes `let mut x`, and a parameter `x:
    /// T` declared at its own node becomes `mut x: T`.
    fn mark_mut_fix(&mut self, name: &str, decl: NodeIdx) {
        if decl == NodeIdx::NONE {
            return;
        }
        let node = self.cx.src.parse.tree.node(decl);
        let kind_ok = match node.kind() {
            SyntaxKind::BindingPattern => true,
            SyntaxKind::Parameter => name != "self",
            _ => false,
        };
        if !kind_ok {
            return;
        }
        let Some(tok) = self.cx.src.tokens(node).find(|t| {
            matches!(
                self.cx.src.tkind(*t),
                Some(TokenKind::Ident | TokenKind::RawIdent)
            )
        }) else {
            return;
        };
        let lo = self.cx.src.token_span(tok).lo;
        let span = hd_base::Span {
            file: self.cx.src.file,
            lo,
            hi: lo,
        };
        let title = format!("mark `{name}` with `mut`");
        self.diags
            .add_fix(&title, FixSafety::Suggestion, &[(span, "mut ")]);
    }
}
