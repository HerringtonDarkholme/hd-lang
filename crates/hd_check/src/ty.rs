//! Type annotations inside bodies (`crates/hd_check/DESIGN.md` (type checking) §2.4): the same forms
//! as headers, lowered by the headers' own named-type lowerer
//! ([`hd_resolve::written`]) through the module scope, the item's type
//! parameters and the closure's interfaces. An `_` is a fresh variable.

use hd_base::{DefId, Span, StageResult};
use hd_diag::Code;
use hd_intern::PathKind;
use hd_resolve::{BindingKind, Generic, HeadKind, ItemData, Src, written};
use hd_syntax::{NodeRef, SyntaxKind, TokenKind};
use hd_tir::ir::{NONE, Ref, Tag};
use hd_types::AdtId;
use hd_types::{ParamRef, RowData, RowId, Ty, TyData, VarKind};

use crate::body::Ck;

/// A written type's bound check, held by [`Ck::header_waits`].
#[derive(Clone, PartialEq)]
pub(crate) struct WrittenBounds {
    t: Ty,
    def: DefId,
    written: Vec<Ty>,
    args: Vec<hd_base::NodeIdx>,
    whole: hd_base::NodeIdx,
}

/// What a (possibly qualified) name in a body reaches.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Named {
    Item(DefId),
    Module(u32),
    /// Bound by a failed `use`: an earlier error, stay quiet.
    Poison,
    /// A module path to a declaration its module does not export: reported
    /// when the path was resolved.
    Missing,
}

pub(crate) use hd_resolve::NameRole;

impl Ck<'_, '_> {
    /// Checks the kinds of explicit arguments to a data, enum, trait or
    /// newtype declaration (`req.row.param.data-owner`,
    /// `req.row.slot.data`). Constructor inference supplies omitted slots;
    /// every written slot still has the declaration's type or row kind.
    /// A written argument of the wrong kind becomes poison, so nothing it
    /// fills reports again. The parameters a local type takes from around
    /// it have no written argument (`names.local-type.refs`).
    pub(crate) fn check_data_targ_kinds(
        &mut self,
        def: DefId,
        generics: &[Generic],
        args: &mut [Ty],
        n: NodeRef<'_>,
    ) {
        let pool = self.pool();
        let written = generics.iter().filter(|g| !g.outer);
        for (i, (arg, generic)) in args.iter_mut().zip(written).enumerate() {
            let data = pool.get(*arg);
            if matches!(data, TyData::Poison | TyData::Infer(_)) {
                continue;
            }
            let row = matches!(data, TyData::Row(_));
            if row == generic.row {
                continue;
            }
            let name = self.cx.names.display_name(def);
            let msg = if generic.row {
                format!(
                    "argument {} of `{name}` is a row parameter: write its row after `$`",
                    i + 1
                )
            } else {
                format!(
                    "argument {} of `{name}` is a type parameter, not a row",
                    i + 1
                )
            };
            self.err(Code::GenericKindMismatch, n, &msg);
            *arg = Ty::POISON;
        }
    }

    /// The identifier segments of a path node, in order.
    pub(crate) fn segments(&self, n: NodeRef<'_>) -> Vec<String> {
        n.direct_tokens()
            .filter(|t| {
                matches!(
                    self.cx.src.tkind(*t),
                    Some(TokenKind::Ident | TokenKind::RawIdent | TokenKind::KwSelfType)
                )
            })
            .map(|t| self.cx.src.text(t).to_owned())
            .collect()
    }

    /// An item name: a local declaration in scope here, else a
    /// module-level name (an item, a module, or nothing).
    pub(crate) fn scope_name(&self, name: &str) -> Option<Named> {
        let sym = self.cx.names.syms.intern(name);
        if let Some(l) = self.cx.locals.at(sym, self.at) {
            return Some(Named::Item(l.def));
        }
        let Some(b) = self.cx.scope_at(self.at).lookup(sym) else {
            // A prelude name of test code (`module.prelude.test-only`).
            if self.in_tests_block() {
                return hd_resolve::test_prelude_item(&self.cx.names, name).map(Named::Item);
            }
            return None;
        };
        match b.kind {
            BindingKind::Item => Some(Named::Item(DefId::from_raw(b.value))),
            BindingKind::Module => Some(Named::Module(b.value)),
            BindingKind::Poison => Some(Named::Poison),
            _ => None,
        }
    }

    /// `module.Item` as the base of a member (`cmp.Ordering.Equal`,
    /// `text.StringBuilder::new`): the module's declaration, `Missing` once
    /// the unknown or private member is reported, or `None` when `n` is not
    /// a name through a module.
    pub(crate) fn module_item(&mut self, n: NodeRef<'_>) -> Option<Named> {
        if n.kind() != SyntaxKind::FieldExpr {
            return None;
        }
        let base = n.children().next()?;
        if base.kind() != SyntaxKind::NameExpr || self.find_local(self.sym_of(base)).is_some() {
            return None;
        }
        let text = self.cx.src.text(self.cx.src.first(base)).to_owned();
        let Some(Named::Module(m)) = self.scope_name(&text) else {
            return None;
        };
        let name = self.cx.src.text(self.cx.src.last(n)).to_owned();
        let Some(def) = self.export(m, &name) else {
            self.missing_export(m, &name, n);
            return Some(Named::Missing);
        };
        Some(Named::Item(def))
    }

    /// Whether a module-level name was bound by a failed `use`.
    pub(crate) fn is_poison_name(&self, name: &str) -> bool {
        matches!(self.scope_name(name), Some(Named::Poison))
    }

    /// The value of a reference to a poisoned name.
    pub(crate) fn poison_value(&mut self, n: NodeRef<'_>) -> (Ref, Ty) {
        self.spec.read_poison_name_mut().set(true);
        (
            self.b.emit(Tag::Poison, NONE, NONE, Ty::POISON, n.index()),
            Ty::POISON,
        )
    }

    /// `module.name` through the module's export. A declaration of the
    /// body's own unit has no export yet, so it is found by its path,
    /// and only when it is `pub` or declared in the body's module
    /// (`module.vis.private-default`): an interface also carries the
    /// private types its headers reach, for markers and `Copy` only (#2349).
    /// Cost: one probe of the module's own unit, not one per unit.
    pub(crate) fn export(&self, module: u32, name: &str) -> Option<DefId> {
        let m = self.cx.scope_at(self.at).modules.get(module as usize)?;
        let sym = self.cx.names.syms.intern(name);
        self.cx
            .lookup
            .ifaces
            .module(m)
            .and_then(|f| f.export(m, sym))
            .map(|e| e.def)
            .or_else(|| {
                let d = self.cx.names.item(m, name);
                let item = self.cx.lookup.item(d)?;
                (item.public || self.declared_here(d)).then_some(d)
            })
    }

    /// A module path `module.name` whose module exports no `name`:
    /// nothing when its declaration is broken, `private-import` when the
    /// module declares it without `pub` (`expr.name.qualified.private`),
    /// else `unknown-import` (`expr.name.qualified.missing`).
    pub(crate) fn missing_export(&mut self, module: u32, name: &str, n: NodeRef<'_>) {
        let path = self
            .cx
            .scope_at(self.at)
            .modules
            .get(module as usize)
            .cloned()
            .unwrap_or_default();
        let sym = self.cx.names.syms.intern(name);
        // A declaration whose source holds a parse diagnostic
        // (`grammar.recovery.item`): that error is the answer.
        if self
            .cx
            .lookup
            .ifaces
            .iter()
            .any(|f| f.broken_names.contains(&(path.clone(), sym)))
        {
            self.spec.read_poison_name_mut().set(true);
            return;
        }
        if self
            .cx
            .lookup
            .ifaces
            .iter()
            .any(|f| f.is_private(&path, sym))
        {
            let msg = format!("`{path}` declares `{name}` without `pub`");
            self.err(Code::PrivateImport, n, &msg);
        } else {
            let msg = format!("`{path}` declares no `{name}`");
            self.err(Code::UnknownImport, n, &msg);
        }
    }

    /// A type parameter or `Self` in scope by name.
    pub(crate) fn type_param(&self, name: &str) -> Option<Ty> {
        if name == "Self" {
            return self.self_ty;
        }
        let symbol = self.cx.names.syms.find(name)?;
        self.gens.last(symbol).map(|(_, ty)| *ty)
    }

    /// [`hd_resolve::iface::type_typo`] in this body's scope.
    pub(crate) fn type_typo(
        &self,
        params: Option<&[hd_base::Symbol]>,
        name: &str,
    ) -> Option<String> {
        let scope = (self.cx.scope_at(self.at), self.cx.locals, self.at);
        let kind = |d| self.kind_of_item(d);
        hd_resolve::iface::type_typo(&self.cx.names, scope, params, name, kind).map(str::to_owned)
    }

    pub(crate) fn kind_of_item(&self, d: DefId) -> Option<HeadKind> {
        self.cx.lookup.item(d).and_then(hd_resolve::Item::kind)
    }

    /// A type constructor already selected by `named_ty_as`, the call
    /// dispatcher's type-kind arms, or the std known-item table. The
    /// driver's closure contains those declarations; failed headers may
    /// leave poison, as at other declaration reads.
    pub(crate) fn ctor(&mut self, def: DefId, args: &[Ty], n: NodeRef<'_>) -> Ty {
        let pool = self.pool();
        let Some(item) = self.cx.lookup.item(def) else {
            return Ty::POISON;
        };
        let args = self.ctor_args(item, args, n);
        match &item.data {
            ItemData::Alias { body, .. } => {
                let alias_params = self.cx.names.known.alias_params;
                hd_resolve::instantiate_alias(pool, alias_params, *body, &args)
            }
            ItemData::Struct(_, _)
            | ItemData::Enum { .. }
            | ItemData::Newtype(..)
            | ItemData::Builtin(_) => {
                pool.intern_ty(&TyData::Adt(AdtId::Declared(def), pool.list(&args)))
            }
            _ => Ty::POISON,
        }
    }

    /// The arguments of the selected declaration: for a local type, the
    /// type parameters it takes from around it, each the one of the same
    /// name in scope here (`names.local-type.refs`); then those written,
    /// then each omitted one's default or a fresh variable.
    pub(crate) fn ctor_args(
        &mut self,
        item: &hd_resolve::Item,
        args: &[Ty],
        n: NodeRef<'_>,
    ) -> Vec<Ty> {
        let pool = self.pool();
        let def = item.def;
        let span = self.cx.src.span(n);
        let with_outer = written::with_outer_args(self, def, args, Some(span));
        let args = with_outer.as_deref().unwrap_or(args);
        // An omitted trailing argument takes its default with the earlier
        // arguments substituted (`types.generic.default.written`).
        let owner = hd_resolve::params_owner(self.cx.names.known, item);
        let mut args = hd_resolve::fill_type_args(pool, owner, &item.generics, args);
        self.complete_args(&item.generics, def, &mut args, n);
        args
    }

    /// Each parameter of `def` past `args`: a lifetime its one argument
    /// (`ref.lifetime.struct`), any other a fresh variable.
    fn complete_args(
        &mut self,
        generics: &[Generic],
        def: DefId,
        args: &mut Vec<Ty>,
        n: NodeRef<'_>,
    ) {
        let pool = self.pool();
        while let Some(g) = generics.get(args.len()) {
            args.push(if g.lifetime {
                hd_resolve::lifetime_arg(pool)
            } else {
                self.infer.fresh(pool, VarKind::General)
            });
        }
        self.row_argument_vars(def, args, n);
    }

    /// A written named type, by the lowerer headers share
    /// ([`hd_resolve::written`]); where a trait goes, a trait value, or a
    /// row alias for a row key.
    fn named_ty_as(&mut self, n: NodeRef<'_>, role: NameRole) -> StageResult<Ty> {
        let pool = self.pool();
        let segs = written::segments(&self.cx.src, n);
        let (def, kind) = match written::head(self, n, &segs, role) {
            written::Head::Item(def, kind) => (def, kind),
            written::Head::Ty(t) | written::Head::SelfTy(t) => return Ok(t),
            written::Head::Poison => return Ok(Ty::POISON),
        };
        // ref.lifetime.not-yet.body: a lifetime argument in a body.
        let toks = &self.cx.src.parse.tokens;
        if Src::child(n, SyntaxKind::TypeArgumentList).is_some_and(|al| {
            al.direct_tokens()
                .any(|t| toks.kind(t) == TokenKind::Lifetime)
        }) {
            self.err(
                Code::ReferencesNotYetChecked,
                n,
                "a lifetime inside a function body is not checked yet",
            );
        }
        // An opaque type in a type argument of a list, a map or a trait
        // borrows nothing (`types.opaque.borrows.position`).
        let known = &self.cx.names.known;
        let borrows = self.opaque_annotation.map(|(_, b)| b);
        if borrows == Some(true)
            && (def == known.list || def == known.map || kind == HeadKind::Trait)
        {
            self.opaque_annotation = self.opaque_annotation.map(|(s, _)| (s, false));
        }
        let args = written::args(self, n, def)?;
        if let (Some((s, _)), Some(b)) = (self.opaque_annotation, borrows) {
            self.opaque_annotation = Some((s, b));
        }
        if role != NameRole::Trait {
            let t = written::apply(self, (def, kind), &args, n, role == NameRole::Referent);
            if t != Ty::POISON {
                self.check_written_bounds(t, (def, &args.tys), (&args.nodes, n))?;
            }
            return Ok(t);
        }
        if kind == HeadKind::Alias {
            // Where a trait goes, only a row alias stands besides a trait
            // (`req.key.traits`, `req.row.alias.type-alias.key`).
            let t = self.ctor(def, &args.tys, n);
            if !matches!(pool.get(t), TyData::Row(_) | TyData::Poison) {
                let msg = format!(
                    "no trait named `{}`: not a trait",
                    segs.last().map_or("", |s| s.0.as_str())
                );
                self.err(Code::UnknownTrait, n, &msg);
                return Ok(Ty::POISON);
            }
            self.check_written_bounds(t, (def, &args.tys), (&args.nodes, n))?;
            return Ok(t);
        }
        // No `Self` is known here.
        let span = self.cx.src.span(n);
        let lookup = self.cx.lookup;
        let names = self.cx.names;
        let view = hd_resolve::assoc::LookupView {
            lookup,
            names: &names,
        };
        let Some(t) = written::trait_value(self, (def, &args), None, &view, span) else {
            return Ok(Ty::POISON);
        };
        self.check_written_bounds(t, (def, &[]), (&args.nodes, n))?;
        Ok(t)
    }

    /// A written type meets the declared bounds of its constructor's
    /// parameters, their bindings among them (`types.generic.bound`,
    /// `types.map-key.declared-bound`, `trait.bound.no-implied.positions`):
    /// one error at the argument that misses a bound. An argument the
    /// written type did not fix waits for inference.
    /// An alias's arguments meet its parameters' bounds where it is
    /// written, as its expansion keeps no trace of them.
    fn check_written_bounds(
        &mut self,
        t: Ty,
        (def, written): (DefId, &[Ty]),
        (arg_nodes, whole): (&[NodeRef<'_>], NodeRef<'_>),
    ) -> StageResult<()> {
        if let Some(waits) = &mut self.header_waits {
            waits.push(WrittenBounds {
                t,
                def,
                written: written.to_vec(),
                args: arg_nodes.iter().map(|n| n.index()).collect(),
                whole: whole.index(),
            });
            return Ok(());
        }
        let pool = self.pool();
        let Some(item) = self.cx.lookup.item(def) else {
            return Ok(());
        };
        let filled;
        // A trait value type is its own `Self` (`trait.bound.unsatisfied`).
        let (owner, self_ty, args) = match pool.get(t) {
            TyData::Adt(AdtId::Declared(d), args) if d == def => (def, None, pool.list_items(args)),
            TyData::TraitValue { def: d, args, .. } if d == def => {
                (def, Some(t), pool.list_items(args))
            }
            _ if matches!(item.data, ItemData::Alias { .. }) => {
                let owner = hd_resolve::params_owner(self.cx.names.known, item);
                let with_outer = written::with_outer_args(self, def, written, None)
                    .unwrap_or_else(|| written.to_vec());
                filled = hd_resolve::fill_type_args(pool, owner, &item.generics, &with_outer);
                (owner, None, filled.as_slice())
            }
            _ => return Ok(()),
        };
        let mut missed = None;
        for (i, arg, tref, bound) in
            crate::written_bounds::goals(pool, owner, &item.generics, self_ty, args)
        {
            if missed == Some(i) {
                continue;
            }
            let at = arg_nodes.get(i).copied().unwrap_or(whole);
            let before = self.diags.len();
            let node = self
                .annotation_origin
                .filter(|(annotation, _)| *annotation == whole.index())
                .map_or(whole.index(), |(_, binding)| binding);
            let outer = self
                .report_site
                .replace(crate::report_origins::Cause { node, root: t });
            let checked = self.require_root_bound_noting(
                tref,
                at,
                Code::UnsatisfiedTraitBound,
                t,
                crate::body::BoundReportKind::Primary,
            );
            self.report_site = outer;
            checked?;
            if self.diags.len() == before {
                self.check_bindings(arg, bound, at)?;
            }
            if self.diags.len() != before {
                missed = Some(i);
            }
        }
        Ok(())
    }

    /// The held checks of `waits`, in the order they were met.
    pub(crate) fn check_held_bounds(&mut self, waits: Vec<WrittenBounds>) -> StageResult<()> {
        let tree = &self.cx.src.parse.tree;
        for w in waits {
            let args: Vec<NodeRef<'_>> = w.args.iter().map(|&i| tree.node(i)).collect();
            self.check_written_bounds(w.t, (w.def, &w.written), (&args, tree.node(w.whole)))?;
        }
        Ok(())
    }

    /// The type arguments of a struct literal or variant construction of
    /// `def` meet its parameters' declared bounds and their bindings, as a
    /// written `def[..]` does (`trait.bound.unsatisfied`,
    /// `trait.bound.no-implied.positions`), a `Copy` bound among them
    /// (`ref.copy.generic.explicit`): one error per argument, at the
    /// construction. An argument still open waits for inference.
    pub(crate) fn check_construct_bounds(&mut self, root: Ty, at: NodeRef<'_>) -> StageResult<()> {
        let pool = self.pool();
        let Some((def, args)) = pool.adt(self.infer.shallow(pool, root)) else {
            return Ok(());
        };
        let args = pool.list_items(args);
        let Some(item) = self.cx.lookup.item(def) else {
            return Ok(());
        };
        let mut missed = None;
        for (i, arg, tref, bound) in
            crate::written_bounds::goals(pool, def, &item.generics, None, args)
        {
            if missed == Some(i) {
                continue;
            }
            let before = self.diags.len();
            let outer = self
                .report_site
                .replace(self.construction_cause(at.index(), root));
            let checked = self.require_root_bound(
                tref,
                at,
                Code::UnsatisfiedTraitBound,
                root,
                crate::body::BoundReportKind::Constructor,
            );
            self.report_site = outer;
            checked?;
            if self.diags.len() == before {
                self.check_bindings(arg, bound, at)?;
            }
            if self.diags.len() != before {
                missed = Some(i);
            }
        }
        Ok(())
    }

    /// A dotted path to an item.
    pub(crate) fn resolve_path<S: AsRef<str>>(&self, segs: &[S]) -> Option<DefId> {
        let first = segs.first()?.as_ref();
        match (self.scope_name(first)?, segs.len()) {
            (Named::Item(d), 1) => Some(d),
            (Named::Module(m), _) if segs.len() >= 2 => {
                if segs.len() == 2 {
                    return self.export(m, segs[1].as_ref());
                }
                let mut module = self.cx.scope_at(self.at).modules.get(m as usize)?.clone();
                for s in &segs[1..segs.len() - 1] {
                    module.push('.');
                    module.push_str(s.as_ref());
                }
                let sym = self.cx.names.syms.intern(segs.last()?.as_ref());
                self.cx
                    .lookup
                    .ifaces
                    .iter()
                    .find_map(|f| f.export(&module, sym))
                    .map(|e| e.def)
            }
            _ => None,
        }
    }

    /// `types.generic.default.later`: a local default sees only the
    /// parameters before its own slot.
    fn generic_default_invisible(&mut self, p: ParamRef, name: &str, n: NodeRef<'_>) -> bool {
        let blocked = p.owner == self.gen_owner
            && self
                .generic_default_from
                .is_some_and(|from| p.index >= from);
        if blocked {
            let msg = format!(
                "`{name}` is not visible here: a generic default names only earlier parameters"
            );
            self.err(Code::BindingNotYetVisible, n, &msg);
        }
        blocked
    }

    /// The declaration of a function or local function parameter, found
    /// among only its active lexical scopes (`req.row.param.unmarked`).
    fn generic_source(&self, p: ParamRef) -> Option<NodeRef<'_>> {
        let node = self.generic_sources.iter().rev().find_map(|scope| {
            let position = usize::from(p.index.checked_sub(scope.first)?);
            (scope.owner == p.owner)
                .then(|| scope.params.get(position).copied())
                .flatten()
        })?;
        Some(self.cx.src.parse.tree.node(node))
    }

    /// A written row: keys, and the body's row parameters by name
    /// (`req.row.param.marked.use`).
    pub(crate) fn row_of(&mut self, n: NodeRef<'_>) -> StageResult<RowId> {
        let mut data = RowData::default();
        for c in n.children().filter(|c| c.kind() == SyntaxKind::NamedType) {
            let segs = self.segments(c);
            if let [name] = segs.as_slice()
                && let Some((_, p)) = self
                    .row_gens
                    .iter()
                    .rev()
                    .find(|(s, _)| self.cx.names.text(*s) == name.as_str())
            {
                let p = *p;
                if !self.generic_default_invisible(
                    ParamRef {
                        owner: p.owner,
                        index: p.index,
                    },
                    name,
                    c,
                ) {
                    data.params.push(p);
                }
                continue;
            }
            if let [name] = segs.as_slice()
                && let Some(t) = self.type_param(name)
                && let TyData::Param(p) = self.pool().get(t)
                && !self.const_gens.iter().any(|(_, c, _)| *c == p)
            {
                if !self.generic_default_invisible(p, name, c) {
                    let msg = format!(
                        "`{name}` is a type parameter, not a row parameter: declare it as `${name}`"
                    );
                    self.err(Code::GenericKindMismatch, c, &msg);
                    if let Some(declaration) = self.generic_source(p) {
                        let span = self.cx.src.span(declaration);
                        self.diags.add_fix(
                            "mark the parameter as a row parameter",
                            hd_diag::FixSafety::Exact,
                            &[(span.before(), "$")],
                        );
                    }
                }
                continue;
            }
            let t = self.named_ty_as(c, NameRole::Trait)?;
            if self.inspectable_key(t, c) {
                continue;
            }
            self.require_complete(t, c);
            let t = self.with_key_bindings(t);
            data.keys.push(t);
        }
        Ok(self.pool().row(&data))
    }

    /// Reports `t` written as a requirement key when it is `Inspectable`
    /// or has it as a supertrait (`req.key.inspectable.error`).
    fn inspectable_key(&mut self, t: Ty, at: NodeRef<'_>) -> bool {
        let pool = self.pool();
        let found = crate::body::is_inspectable_key(
            self.cx.lookup,
            pool,
            self.cx.names.known.inspectable,
            t,
        );
        if found {
            let msg = format!(
                "{} is `Inspectable` or extends it, so it cannot be a requirement key",
                self.show(t)
            );
            self.err(Code::InspectableRequirement, at, &msg);
        }
        found
    }

    /// A trait value type binds every associated type of its trait and
    /// supertraits (trait.dyn.binding.complete.reference-values, req.key.binding.complete).
    fn require_complete(&mut self, t: Ty, at: NodeRef<'_>) {
        let view = hd_resolve::assoc::LookupView {
            lookup: self.cx.lookup,
            names: &self.cx.names,
        };
        if let Some(msg) = hd_resolve::assoc::incomplete_message(&self.cx.names, &view, t) {
            self.err(Code::InvalidDynType, at, &msg);
        }
    }

    /// A binding annotation and the reference slots it writes `'static`.
    /// Both local and module bindings use the same placement and checks.
    pub(crate) fn binding_type(&mut self, n: NodeRef<'_>) -> StageResult<(Ty, Vec<u32>)> {
        let slots = self.static_slots(n).unwrap_or_default();
        let nodes = slots.iter().flatten().copied().collect();
        let outer = std::mem::replace(&mut self.static_annotation, nodes);
        let ty = self.ty_node(n);
        self.static_annotation = outer;
        let ty = ty?;
        let mut statics = Vec::new();
        if self.pool().ref_slots(ty) == slots.len() {
            statics.extend(
                (0..slots.len())
                    .filter(|&k| slots[k].is_some())
                    .map(hd_tir::ir::u32_of),
            );
        } else if slots.iter().any(Option::is_some) {
            self.err(
                Code::ReferencesNotYetChecked,
                n,
                "a lifetime inside a function body is not checked yet",
            );
        }
        Ok((ty, statics))
    }

    /// The type a type node names.
    /// The reference slots of type node `n`, in
    /// [`hd_types::Types::ref_slots`] order, each with its `&'static` node
    /// if it is written so (`ref.static.form`): the reference type nodes in
    /// preorder, as [`Ck::closure_param_annotation`] places written
    /// lifetimes. `None` when a part may place its slots elsewhere: an
    /// alias, a union, a function, `impl`, projection, context or rest
    /// type, or a counted reference; the caller checks the count after
    /// lowering. One pass over the annotation's nodes.
    pub(crate) fn static_slots(&self, n: NodeRef<'_>) -> Option<Vec<Option<hd_base::NodeIdx>>> {
        self.static_slots_in(n, false)
    }

    /// [`Self::static_slots`], where with `functions` a function type is a
    /// slot of its own that holds no reference slot of `n`'s: its inputs'
    /// and result's references are its own (`fn.type.lifetime.position`).
    fn static_slots_in(
        &self,
        n: NodeRef<'_>,
        functions: bool,
    ) -> Option<Vec<Option<hd_base::NodeIdx>>> {
        let toks = &self.cx.src.parse.tokens;
        let tree = &self.cx.src.parse.tree;
        let in_function = |c: NodeRef<'_>| {
            std::iter::successors(tree.parent(c.index()), |&x| tree.parent(x))
                .take_while(|&x| x != tree.parent(n.index()).unwrap_or(hd_base::NodeIdx::NONE))
                .any(|x| tree.node(x).kind() == SyntaxKind::FunctionType)
        };
        let mut out = Vec::new();
        for c in std::iter::once(n).chain(n.descendants()) {
            let kind = c.kind();
            if functions && (kind == SyntaxKind::FunctionType || in_function(c)) {
                continue;
            }
            let unplaced = matches!(
                kind,
                SyntaxKind::UnionType
                    | SyntaxKind::FunctionType
                    | SyntaxKind::ImplType
                    | SyntaxKind::ProjectionType
                    | SyntaxKind::ContextType
                    | SyntaxKind::RestType
            ) || kind == SyntaxKind::RefType
                && c.direct_token(toks, hd_syntax::TokenKind::Star).is_some()
                // An alias places what it is given anywhere, so it may
                // hold no reference: `i32` is one.
                || kind == SyntaxKind::NamedType && self.alias_with_refs(c);
            if unplaced {
                return None;
            }
            if kind == SyntaxKind::RefType {
                out.push(self.static_ref_type(c).then_some(c.index()));
            }
        }
        Some(out)
    }

    /// Whether the named type `c` is an alias that holds a reference, or
    /// is given one, so it may place its reference slots anywhere.
    fn alias_with_refs(&self, c: NodeRef<'_>) -> bool {
        let alias = self.resolve_path(&self.segments(c)).and_then(|d| {
            match &self.cx.lookup.item(d)?.data {
                ItemData::Alias { body, .. } => Some(*body),
                _ => None,
            }
        });
        alias.is_some_and(|body| {
            self.pool().ref_slots(body) != 0
                || c.descendants().any(|r| r.kind() == SyntaxKind::RefType)
        })
    }

    /// Whether `n` is a reference type written `&'static T` (`ref.static.form`).
    pub(crate) fn static_ref_type(&self, n: NodeRef<'_>) -> bool {
        n.kind() == SyntaxKind::RefType
            && n.direct_token(&self.cx.src.parse.tokens, hd_syntax::TokenKind::Lifetime)
                .is_some_and(|t| self.cx.src.text(t) == "'static")
    }

    pub(crate) fn ty_node(&mut self, n: NodeRef<'_>) -> StageResult<Ty> {
        let t = self.ty_node_as(n, NameRole::Type)?;
        // A written type reports its local references itself
        // (`local_refs::declarations`).
        self.spec.declared_tys_mut().insert(t);
        Ok(t)
    }

    /// The written arguments of `tl` for the parameters `gens`: a const
    /// slot's argument evaluated (`types.generic.const.argument`), any
    /// other lowered as a type.
    pub(crate) fn explicit_targs(
        &mut self,
        owner: NodeRef<'_>,
        tl: NodeRef<'_>,
        gens: &[Generic],
    ) -> StageResult<Vec<Ty>> {
        let mut out = Vec::new();
        let mut count = None;
        for (i, t) in tl
            .children()
            .filter(|c| c.kind().is_type() || c.kind() == SyntaxKind::ConstArgument)
            .enumerate()
        {
            out.push(self.explicit_slot_arg(owner, t, gens.get(i), i)?);
            if i == 1 {
                count = Some(t);
            }
        }
        // `Simd::[u8, 3]` names a vector type as `Simd[u8, 3]` does
        // (`types.simd.lane-count.type`); only a const second argument
        // asks which item the owner names.
        if let Some(count) = count
            && let TyData::Const(c) = self.pool().get(out[1])
            && let Some(def) = self.resolve_path(&self.segments_expr(owner))
            && let Some(msg) = self.cx.names.known.lane_count_error(
                def,
                || Some(TyData::Const(c)),
                || {
                    format!(
                        "{}{}",
                        self.cx.src.node_text(owner),
                        self.cx.src.node_text(tl)
                    )
                },
            )
        {
            self.err(Code::SimdLaneCount, count, &msg);
        }
        Ok(out)
    }

    /// One written argument `t` at `position` for the parameter `g` of the
    /// item `owner` names.
    pub(crate) fn explicit_slot_arg(
        &mut self,
        owner: NodeRef<'_>,
        t: NodeRef<'_>,
        g: Option<&Generic>,
        position: usize,
    ) -> StageResult<Ty> {
        if g.is_some_and(|g| g.default == Some(Ty::POISON)) {
            return Ok(Ty::POISON);
        }
        if let Some(prim) = g.and_then(|g| g.const_type) {
            return Ok(written::const_arg(self, t, Some(prim)));
        }
        if t.kind() == SyntaxKind::ConstArgument {
            let msg = hd_resolve::generic_kind_mismatch(
                position,
                self.cx.src.node_text(owner),
                g.map_or("type", Generic::kind_name),
                "a const expression",
            );
            self.err(Code::GenericKindMismatch, t, &msg);
            return Ok(Ty::POISON);
        }
        // `ref.static.form`: `'static` is written wherever `&T` may be, and
        // is checked at the call's arguments (`Self::static_targs`).
        let slots = self.static_slots_in(t, true).unwrap_or_default();
        let nodes = slots.iter().flatten().copied().collect();
        let outer = std::mem::replace(&mut self.static_annotation, nodes);
        let ty = self.explicit_targ(t, g.is_some_and(|g| g.row));
        self.static_annotation = outer;
        let ty = ty?;
        if slots.iter().any(Option::is_some) && self.pool().ref_slots(ty) == slots.len() {
            let statics = (0..slots.len()).filter(|&k| slots[k].is_some());
            let position = u16::try_from(position).unwrap_or(u16::MAX);
            self.static_targs.insert(
                (owner.index(), position),
                statics.map(hd_tir::ir::u32_of).collect(),
            );
        }
        Ok(ty)
    }

    /// A type written in an explicit type-argument list of an expression:
    /// the expression infers the arguments it leaves out. In the slot of a
    /// row parameter (`row_slot`), a bare key is a kind error whose fix
    /// adds `$` (`fn.generic.explicit.row-dollar`).
    pub(crate) fn explicit_targ(&mut self, n: NodeRef<'_>, row_slot: bool) -> StageResult<Ty> {
        if row_slot
            && n.kind() == SyntaxKind::NamedType
            && Src::child(n, SyntaxKind::TypeArgumentList).is_none()
        {
            let segs = self.segments(n);
            let param = matches!(segs.as_slice(), [s] if self.type_param(s).is_some());
            if !param
                && self
                    .resolve_path(&segs)
                    .is_some_and(|d| self.kind_of_item(d) == Some(HeadKind::Trait))
            {
                let name = segs.join(".");
                let msg = format!(
                    "`{name}` is one key, but this slot takes a row: write it after `$`, as in `$ {name}`"
                );
                self.err(Code::GenericKindMismatch, n, &msg);
                let span = self.cx.src.span(n);
                let at = span.before();
                self.diags.add_fix(
                    "insert `$` before the key",
                    hd_diag::FixSafety::Exact,
                    &[(at, "$ ")],
                );
                return Ok(Ty::POISON);
            }
        }
        let outer = std::mem::replace(&mut self.in_explicit_targs, true);
        let t = self.ty_node(n);
        self.in_explicit_targs = outer;
        t
    }

    /// A key with the bindings its trait's supertrait lists fix added, so
    /// `$ PriceFeed` and `$ PriceFeed[Item = i32]` are one key
    /// (req.key.binding.identity.super).
    fn with_key_bindings(&self, t: Ty) -> Ty {
        let view = hd_resolve::assoc::LookupView {
            lookup: self.cx.lookup,
            names: &self.cx.names,
        };
        hd_resolve::assoc::with_super_bindings(self.pool(), &view, t)
    }

    /// The trait value type a requirement key names, with its trait;
    /// `None` once an error is reported. A key that names no trait, such
    /// as `i32`, is `unknown-trait`.
    pub(crate) fn key_node(&mut self, n: NodeRef<'_>) -> StageResult<Option<(Ty, DefId)>> {
        let t = self.ty_node_as(n, NameRole::Trait)?;
        if t == Ty::POISON || self.inspectable_key(t, n) {
            return Ok(None);
        }
        let t = self.with_key_bindings(t);
        if let TyData::TraitValue { def, .. } = self.pool().get(t) {
            return Ok(Some((t, def)));
        }
        let msg = format!("no trait named `{}`: not a trait", self.show(t));
        self.err(hd_diag::Code::UnknownTrait, n, &msg);
        Ok(None)
    }

    pub(crate) fn ty_node_as(&mut self, root: NodeRef<'_>, role: NameRole) -> StageResult<Ty> {
        let pool = self.pool();
        let src = self.cx.src;
        let known = self.cx.names.known;
        if root.kind() == SyntaxKind::RefType
            && self.written_lifetimes.is_none()
            && root
                .direct_token(&self.cx.src.parse.tokens, hd_syntax::TokenKind::Lifetime)
                .is_some()
            && (self.static_annotation)
                .binary_search_by_key(&root.index().raw(), |x| x.raw())
                .is_err()
        {
            self.err(
                Code::ReferencesNotYetChecked,
                root,
                "a lifetime inside a function body is not checked yet",
            );
        }
        hd_resolve::ty_form(pool, known, src, root, role, |n, role, input| {
            match input {
                Err((code, message)) => {
                    self.err(code, n, &message);
                    return Ok(Ty::POISON);
                }
                Ok(Some(mut data)) => {
                    if let TyData::Fn {
                        params,
                        result,
                        deps,
                        ..
                    } = &mut data
                    {
                        *deps = pool.fn_deps_written(pool.list_items(*params), *result, &[]);
                    }
                    if let TyData::Ref { mutable: true, .. } = data
                        && self.static_ref_type(n)
                    {
                        self.err(Code::StaticReferenceMut, n,
                            "a static reference is read-only: `&'static mut T` is not a type, since a source that can change would need a count; write `&'static T`, or `*mut T` for a shared value that changes");
                    }
                    let mut t = pool.intern_ty(&data);
                    if n.kind() == SyntaxKind::DynType {
                        t = self.with_key_bindings(t);
                        self.require_complete(t, n);
                    }
                    return Ok(t);
                }
                Ok(None) => (),
            }
            // Function rows are not separately declared type annotations.
            if n.kind() == SyntaxKind::RequirementRow
                && (n.index() == root.index() || root.kind() == SyntaxKind::FunctionType)
            {
                let r = self.row_of(n)?;
                return Ok(pool.intern_ty(&TyData::Row(r)));
            }
            if n.index() != root.index() {
                // The existing type traversal peels these wrappers. Its
                // one expected payload still shares the binding origin;
                // separate tuple/type arguments remain separate causes.
                let outer = self.annotation_origin;
                if matches!(
                    root.kind(),
                    SyntaxKind::OptionalType | SyntaxKind::ParenType | SyntaxKind::RefType
                ) && let Some((annotation, binding)) = outer
                    && annotation == root.index()
                {
                    self.annotation_origin = Some((n.index(), binding));
                }
                if matches!(
                    root.kind(),
                    SyntaxKind::OptionalType | SyntaxKind::ParenType | SyntaxKind::RefType
                ) && self.spec.annotation_payload == Some(root.index())
                {
                    self.spec.annotation_payload_mut().set(Some(n.index()));
                }
                let checked = if root.kind() == SyntaxKind::DynType {
                    self.named_ty_as(n, NameRole::Trait)
                } else if root.kind() == SyntaxKind::ParenType || role != NameRole::Type {
                    self.ty_node_as(n, role)
                } else {
                    self.ty_node(n)
                };
                self.annotation_origin = outer;
                return checked;
            }
            let first = |me: &mut Self, n: NodeRef<'_>| -> StageResult<Ty> {
                n.children()
                    .find(|c| c.kind().is_type())
                    .map_or(Ok(Ty::VOID), |c| me.ty_node(c))
            };
            Ok(match n.kind() {
                SyntaxKind::NamedType => {
                    let t = self.named_ty_as(n, role)?;
                    // A row alias is row-kinded (`req.row.alias.type-or-key`).
                    if matches!(pool.get(t), TyData::Row(_)) {
                        let name = self.segments(n).join(".");
                        let msg = format!(
                            "`{name}` is a row alias, not a type or one key: write it in a row after `$`, as in `$ {name}`"
                        );
                        self.err(hd_diag::Code::GenericKindMismatch, n, &msg);
                        return Ok(Ty::POISON);
                    }
                    t
                }
                SyntaxKind::ContextType => {
                    let row = n.children().find(|c| c.kind().is_type()).filter(|c| {
                        c.kind() == SyntaxKind::RequirementRow
                            && c.direct_token(&self.cx.src.parse.tokens, TokenKind::Dollar)
                                .is_some()
                    });
                    let Some(row) = row else {
                        // The brackets are a row slot (`req.context.dollar`).
                        self.err(
                            hd_diag::Code::GenericKindMismatch,
                            n,
                            "`$.Context[...]` takes a row written after `$`",
                        );
                        return Ok(Ty::POISON);
                    };
                    let r = self.row_of(row)?;
                    if !pool.row_data(r).params.is_empty() {
                        self.err(
                            hd_diag::Code::RowParameterInContext,
                            row,
                            "`$.Context[...]` takes only a concrete row, not a row parameter",
                        );
                        return Ok(Ty::POISON);
                    }
                    pool.intern_ty(&TyData::Context(r))
                }
                SyntaxKind::ImplType => {
                    match self.impl_params.iter().find(|(i, _)| *i == n.index()) {
                        Some(&(_, t)) => t,
                        None => self.declared_opaque_annotation(n)?,
                    }
                }
                SyntaxKind::InferType => {
                    let v = self.infer.fresh(pool, VarKind::General);
                    self.row_argument_vars(DefId::NONE, &[v], n);
                    v
                }
                SyntaxKind::ProjectionType => {
                    let base = first(self, n)?;
                    self.add_projection_clauses(base);
                    let t = n.name_part(&self.cx.src.parse.tokens);
                    let name = self.cx.src.text(t).to_owned();
                    let Some((trait_, args)) = self.assoc_owner(base, &name) else {
                        // No bound declares the name: an associated-type
                        // error at the projection (`trait.assoc.no-type`). A
                        // type with no bound, a concrete one included,
                        // selects none either.
                        // A bound that names no trait was reported, and
                        // left a clause on no trait.
                        let env = &self.spec.env;
                        let clauses = || env.clauses_of(base).iter().map(|&i| i as usize);
                        if base == Ty::POISON
                            || clauses().any(|i| env.clause_trait()[i] == DefId::NONE)
                        {
                            return Ok(Ty::POISON);
                        }
                        let bounded = clauses().next().is_some();
                        let msg = if bounded {
                            format!("`{name}` names no associated type that any bound declares")
                        } else {
                            format!("`{name}` projects from a type with no bound that declares it")
                        };
                        self.err(Code::UnknownAssociatedType, n, &msg);
                        return Ok(Ty::POISON);
                    };
                    let assoc = self.cx.names.member(trait_, PathKind::Member, &name);
                    self.normalize(pool.intern_ty(&TyData::Assoc {
                        assoc,
                        trait_,
                        self_ty: base,
                        args,
                    }))?
                }
                _ => Ty::POISON,
            })
        })
    }
}

/// A body's scope for the written-type lowerer headers share: its
/// generic stacks, module scope and inference holes.
impl<'c> written::Scope<'c> for Ck<'_, 'c> {
    type Stop = hd_base::NotImplemented;

    fn names(&self) -> hd_resolve::Names<'c> {
        self.cx.names
    }

    fn src(&self) -> Src<'c> {
        self.cx.src
    }

    fn pool(&self) -> hd_types::Types<'c> {
        Ck::pool(self)
    }

    fn diags(&mut self) -> &mut hd_diag::DiagBuf {
        self.diags
    }

    fn param(&mut self, sym: hd_base::Symbol, n: NodeRef<'_>) -> Option<written::Param> {
        if let Some(&(_, p, prim)) = self.const_gens.iter().rev().find(|c| c.0 == sym) {
            return Some(written::Param::Const(p, Some(prim)));
        }
        let &(_, t) = self.gens.last(sym)?;
        // A parameter whose declaration failed is poison, reported there.
        if t == Ty::POISON {
            return Some(written::Param::Hidden);
        }
        let TyData::Param(p) = self.pool().get(t) else {
            return Some(written::Param::Type(t));
        };
        let name = self.cx.names.text(sym);
        if self.generic_default_invisible(p, name, n) {
            return Some(written::Param::Hidden);
        }
        if self
            .row_gens
            .iter()
            .any(|(_, r)| r.owner == p.owner && r.index == p.index)
        {
            return Some(written::Param::Row);
        }
        Some(written::Param::Type(t))
    }

    fn self_ty(&mut self) -> Option<Ty> {
        self.self_ty
    }

    fn poisoned(&mut self, sym: hd_base::Symbol) -> bool {
        let poisoned = self.is_poison_name(self.cx.names.text(sym));
        if poisoned {
            self.spec.read_poison_name_mut().set(true);
        }
        poisoned
    }

    fn resolve(&mut self, segs: &written::Segs, n: NodeRef<'_>) -> written::Found {
        let names: Vec<&str> = segs.iter().map(|s| s.0.as_str()).collect();
        if let Some(def) = self.resolve_path(&names) {
            if let [before @ .., (_, last)] = segs.as_slice() {
                let before: Vec<_> = before.iter().map(|&(_, t)| t).collect();
                self.note_modules(&before);
                let span = self.cx.src.token_span(*last);
                self.note_use_at(def, &[], span);
            }
            // A declaration whose header failed is poison.
            return match self.kind_of_item(def) {
                Some(kind) => written::Found::Item(def, kind),
                None => written::Found::Reported,
            };
        }
        if let [_] = names.as_slice() {
            return written::Found::None;
        }
        // `names.type.qualified`: through a module in scope, a missing
        // declaration is `unknown-import`; a first name that is no module
        // is `unknown-name`, as in a signature.
        if let (Some(Named::Module(m)), [_, name]) = (self.scope_name(names[0]), &names[..]) {
            self.missing_export(m, name, n);
        } else {
            let msg = format!("`{}` is not defined", names[0]);
            self.err(Code::UnknownName, n, &msg);
        }
        written::Found::Reported
    }

    /// A parameter in scope here is no enclosing one left out.
    fn is_outer(&self, sym: hd_base::Symbol, at: u32) -> bool {
        self.gens.last(sym).is_none()
            && !self.const_gens.iter().any(|c| c.0 == sym)
            && !self.row_gens.iter().any(|r| r.0 == sym)
            && self.cx.is_enclosing_parameter(self.cx.names.text(sym), at)
    }

    fn import_hint(&self, name: &str) -> hd_resolve::iface::ImportHint {
        Ck::import_hint(self, name)
    }

    fn type_typo(&self, name: &str) -> Option<String> {
        let params: Vec<hd_base::Symbol> = self.gens.iter().map(|g| g.0).collect();
        Ck::type_typo(self, Some(&params), name)
    }

    fn generics<R>(&self, def: DefId, f: impl FnOnce(&[Generic]) -> R) -> Option<R> {
        self.cx.lookup.item(def).map(|item| f(&item.generics))
    }

    fn ty(&mut self, n: NodeRef<'_>) -> StageResult<Ty> {
        self.ty_node(n)
    }

    fn row(&mut self, n: NodeRef<'_>) -> StageResult<RowId> {
        self.row_of(n)
    }

    fn tuple_bounded(&self, t: Ty) -> bool {
        let tuple = self.cx.names.known.tuple;
        self.spec
            .env
            .clauses_of(t)
            .iter()
            .any(|&i| self.spec.env.clause_trait()[i as usize] == tuple)
    }

    /// The enclosing trait's `Self` a local type takes is a parameter
    /// named `Self` in a local impl of that type, whose own `Self` is the
    /// local type.
    fn outer_arg(&self, name: hd_base::Symbol) -> Option<Ty> {
        let pool = self.pool();
        if let Some((_, p, _)) = self.const_gens.iter().rev().find(|c| c.0 == name) {
            return Some(pool.intern_ty(&TyData::Param(*p)));
        }
        if let Some((_, p)) = self.row_gens.iter().rev().find(|r| r.0 == name) {
            let row = pool.row(&RowData {
                keys: vec![],
                params: vec![*p],
            });
            return Some(pool.intern_ty(&TyData::Row(row)));
        }
        let text = self.cx.names.text(name);
        (text == "Self")
            .then(|| self.gens.last(name))
            .flatten()
            .map(|(_, t)| *t)
            .or_else(|| self.type_param(text))
    }

    fn alias(&mut self, def: DefId, args: &[Ty], _: Span) -> Ty {
        let Some(ItemData::Alias { body, .. }) = self.cx.lookup.item(def).map(|i| &i.data) else {
            return Ty::POISON;
        };
        hd_resolve::instantiate_alias(self.pool(), self.cx.names.known.alias_params, *body, args)
    }

    fn infers_omitted(&self) -> bool {
        self.in_explicit_targs
    }

    fn complete(&mut self, def: DefId, args: &mut Vec<Ty>, n: NodeRef<'_>) {
        let Some(item) = self.cx.lookup.item(def) else {
            return;
        };
        self.complete_args(&item.generics, def, args, n);
    }

    fn tops(&mut self) -> std::sync::Arc<hd_resolve::TopBindings> {
        let src = self.cx.src;
        self.cx.init.borrow_mut().top_bindings(&src)
    }

    fn runtime_local(&self, sym: hd_base::Symbol) -> bool {
        self.find_local(sym).is_some()
    }

    fn const_item(
        &mut self,
        sym: hd_base::Symbol,
        _: bool,
    ) -> hd_resolve::const_eval::ConstName<'c> {
        use hd_resolve::const_eval::ConstName;
        match self.scope_name(self.cx.names.text(sym)) {
            Some(Named::Item(d)) => {
                if self
                    .cx
                    .lookup
                    .item(d)
                    .is_some_and(|item| item.sig().is_some())
                {
                    ConstName::Runtime
                } else {
                    ConstName::Type
                }
            }
            Some(Named::Poison) => {
                self.spec.read_poison_name_mut().set(true);
                ConstName::Poison
            }
            _ => ConstName::Unknown,
        }
    }
}
