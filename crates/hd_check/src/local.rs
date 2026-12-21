//! Block-local declarations in a body (`crates/hd_tir/DESIGN.md` "Local items
//! lift to hidden module items"). A local `data`, `enum`, `trait`, `type`
//! or `impl` is a hidden module item, lowered and checked as one; its
//! statement here executes nothing (`names.local-type.static`,
//! `names.local-impl.static`) and only checks what depends on where it
//! stands. A local `fn` is a named closure value whose name its own body
//! sees (`fn.local.capture-rules`, `names.local-fn.visible`).
//!
//! A generic local `fn` is checked once over its own type parameters, as a
//! named generic function is. Its closure body is a generic sub-body
//! (`sub_flags::GENERIC`): every use of its name instantiates it with the
//! captures of its declaration, and collection makes one code instance per
//! instantiation (`fn.type.generic.*` for a use as a value).

use crate::body::Deferred;
use hd_base::{DefId, LocalId, NotImplemented, Stage, StageResult};
use hd_diag::Code;
use hd_resolve::{Generic, HeadKind, ItemData, Src};
use hd_syntax::{NodeRef, SyntaxKind, TokenKind};
use hd_tir::ir::{NONE, Ref, Tag, local_flags, sub_flags};
use hd_types::AdtId;
use hd_types::solver::TraitRef;
use hd_types::{ParamRef, Ty, TyData, VarKind};

use crate::body::{Ck, PendingGoal, Waiting};
use crate::expr::ClosureParts;
use crate::ty::NameRole;

/// Source declarations for the generic parameters currently in scope.
/// A local declaration leaves no entry after its header and body are checked.
#[derive(Clone, PartialEq)]
pub(crate) struct GenericSource {
    pub owner: hd_base::DefId,
    pub first: u16,
    pub params: Vec<hd_base::NodeIdx>,
}

/// A generic local function: what a use of its name instantiates.
#[derive(Clone, Debug, PartialEq)]
pub struct LocalGeneric {
    /// Its closure's sub-body.
    pub sub: u32,
    /// Its own type parameters: `Param`s of the body's generics owner
    /// numbered from `first`, after the owner's own and those of earlier
    /// generic local functions.
    pub first: u16,
    pub params: Vec<Ty>,
    pub generics: Vec<Generic>,
    /// Its function type over them; while its body is checked, the type
    /// its written result and row give.
    pub fn_ty: Ty,
    /// Input occurrences of its own parameters, shared by inferred calls.
    /// An input with unresolved inference variables is not cached.
    pub const_inputs: Option<std::sync::Arc<[bool]>>,
    /// The outer locals it captures, settled for the whole lexical group
    /// before its final body check.
    pub caps: Option<Vec<LocalId>>,
}

/// A local function's parameters as its calls see them: the names, for
/// named arguments, and each default's hidden closure.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LocalForm {
    pub name: String,
    pub names: Vec<hd_base::Symbol>,
    /// The hidden local holding the closure of each parameter's default,
    /// over the earlier parameters (`fn.default.eval`).
    pub defaults: Vec<Option<hd_base::Symbol>>,
}

/// A direct local-function call keeps its declaration and result context
/// until argument inference has finished.
pub(crate) struct LocalCall<'a> {
    pub local: LocalId,
    pub form: &'a LocalForm,
    pub vars: Option<Vec<Ty>>,
    pub want: Option<Ty>,
}

/// The defaults of the local function a call is checking arguments for.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LocalDefaults {
    pub defaults: Vec<Option<hd_base::Symbol>>,
    /// A generic local function's type arguments at this call, which its
    /// default closures are instantiated at too.
    pub vars: Option<Vec<Ty>>,
}

impl Ck<'_, '_> {
    /// A local type, trait or impl declaration statement.
    pub(crate) fn local_decl(&mut self, s: NodeRef<'_>) -> StageResult<()> {
        let lo = self.cx.src.span(s).lo;
        let Some(l) = self.cx.locals.starting_at(lo).copied() else {
            // `lower::heads` registers executable-suite declarations.
            // Only a trait-less derivation block has no item: lowering
            // reports `misplaced-derivation` (`annot.no-trait.local`).
            return Ok(());
        };
        if l.kind == HeadKind::Impl {
            return self.local_impl(l.def, s);
        }
        let name = self.cx.names.text(l.name).to_owned();
        // `names.type-param.no-redeclare.body`, `names.local-type.duplicate`.
        let earlier = self.cx.locals.declared_earlier(&l);
        let value = self.scopes.top().contains_key(&l.name);
        if self.gens.contains(l.name) {
            let msg = format!("`{name}` is a type parameter in scope");
            self.err(Code::DuplicateBinding, s, &msg);
        } else if earlier || value {
            let msg = format!("`{name}` is already declared in this scope");
            self.err(Code::DuplicateBinding, s, &msg);
        }
        Ok(())
    }

    /// A local impl: it must involve a local type or trait
    /// (`trait.impl.local.inherent`, `trait.impl.local.nonlocal`), and its
    /// target must implement the trait's supertraits through the impls
    /// known here (`names.member.known-impl`).
    fn local_impl(&mut self, def: DefId, s: NodeRef<'_>) -> StageResult<()> {
        let Some(it) = self.cx.lookup.item(def) else {
            return Ok(());
        };
        let ItemData::Impl {
            trait_, self_ty, ..
        } = &it.data
        else {
            return Ok(());
        };
        let pool = self.pool();
        let target = match pool.get(self.resolved(*self_ty)) {
            TyData::Adt(AdtId::Declared(def), _) => self.cx.names.is_local(def),
            _ => false,
        };
        let names = self.cx.names;
        let involved = target || (*trait_ != DefId::NONE && names.is_local(*trait_));
        if !involved {
            let msg = if *trait_ == DefId::NONE {
                "a local inherent implementation must target a local type".to_owned()
            } else {
                format!(
                    "implementing {} for {} belongs at module scope; a local implementation involves a local type or trait",
                    names.display_name(*trait_),
                    self.show(*self_ty)
                )
            };
            self.err(Code::LocalImplNonlocalPair, s, &msg);
            return Ok(());
        }
        let view = self.cx.impls.hiding(self.unseen());
        let hcx = crate::header::HeaderCx {
            names,
            lookup: self.cx.lookup,
            impls: &view,
            global: self.cx.global,
            solver: self.cx.solver,
            session: self.cx.session,
            fuel: self.cx.fuel,
        };
        for f in crate::header::local_supertraits(&hcx, it)? {
            // A local impl is part of its body, which is too complex.
            if f.code == Code::ItemTooComplex {
                return crate::body::out_of_fuel();
            }
            self.err(f.code, s, &f.message);
        }
        Ok(())
    }

    /// `fn name(params) -> R: body` in a block: a closure bound to `name`
    /// (`fn.local.declare`, `fn.local.scope`).
    pub(crate) fn local_fn(&mut self, n: NodeRef<'_>) -> StageResult<()> {
        let src = self.cx.src;
        let toks = &src.parse.tokens;
        let t = n.name_part(toks);
        let name = src.symbol(t, self.cx.names.syms);
        let generics = Src::child(n, SyntaxKind::GenericParameterList);
        if let Some(gl) = generics {
            // `names.type-param.no-redeclare.body`: `fn convert[T]` inside
            // `fn work[T]`.
            let mut reused = false;
            for g in gl.children() {
                // ref.lifetime.not-yet.local-or-newtype-owner: a local
                // function's lifetime.
                if g.kind() == SyntaxKind::LifetimeParameter {
                    let msg = format!(
                        "lifetime `{}` is not checked yet",
                        src.text(g.first_token())
                    );
                    self.err(Code::ReferencesNotYetChecked, g, &msg);
                    continue;
                }
                if let Some(gt) = g.name(toks) {
                    let gs = src.symbol(gt, self.cx.names.syms);
                    if self.gens.contains(gs) {
                        let msg = format!("`{}` is a type parameter in scope", src.text(gt));
                        self.err(Code::DuplicateBinding, g, &msg);
                        reused = true;
                    }
                }
            }
            if reused {
                return Ok(());
            }
        }
        let params = Src::child(n, SyntaxKind::ParameterList);
        // `names.local-fn.rules`: a local value's duplicate rule.
        if self.scopes.top().contains_key(&name) {
            let msg = format!("`{}` is already bound in this scope", src.text(t));
            self.err(Code::DuplicateBinding, n, &msg);
        }
        // A local function is a free one, which the parser builds with
        // its suite.
        let body = n.part(SyntaxKind::Block);
        let mut parts = ClosureParts {
            params,
            ret: n
                .children()
                .find(|c| c.kind().is_type() && c.kind() != SyntaxKind::RequirementRow),
            row: Src::child(n, SyntaxKind::RequirementRow),
            body,
            suspends: n.direct_token(toks, TokenKind::Bang).is_some(),
            name: Some(name),
            reassignable: false,
            generic: None,
            upto: None,
            form: None,
        };
        // A parameter past the limit is left out (`fn.limit.parameters`);
        // the closure reports the first.
        let param_nodes: Vec<NodeRef<'_>> = params
            .iter()
            .flat_map(|p| p.children())
            .filter(|c| c.kind() == SyntaxKind::Parameter)
            .take(hd_base::limits::FN_PARAMS as usize)
            .collect();
        self.default_order(&param_nodes);
        let mut form = LocalForm {
            name: src.text(t).to_owned(),
            names: Vec::new(),
            defaults: vec![None; param_nodes.len()],
        };
        for (i, p) in param_nodes.iter().enumerate() {
            let pname = p
                .name(toks)
                .map_or_else(|| format!("${i}"), |t| src.text(t).to_owned());
            form.names.push(self.cx.names.syms.intern(&pname));
        }
        // `types.impl-parameter.anonymous`: an `impl Trait` parameter
        // makes the function generic, as a written parameter does.
        let anonymous = param_nodes
            .iter()
            .any(|p| Src::type_child(*p).is_some_and(|t| t.kind() == SyntaxKind::ImplType));
        if generics.is_some() || anonymous {
            return self.generic_local_fn(n, generics, parts, form, &param_nodes);
        }
        // `fn.default.eval`: each default is a closure of the earlier
        // parameters, declared before the function, so it sees the
        // enclosing locals as the function does.
        for (i, p) in param_nodes.iter().enumerate() {
            let Some(e) = Self::default_expr(*p) else {
                continue;
            };
            let hidden = self.hidden_default(&form.name, form.names[i]);
            self.default_closure(*p, i, hidden, e, params, None)?;
            form.defaults[i] = Some(hidden);
        }
        parts.form = Some(form);
        let (r, ft, own) = self.closure_with(n, &parts, None)?;
        let l = named_closure_binding(own)?;
        self.b.body_mut().local_ty[l.idx()] = ft;
        self.set_local(l, r, n.index());
        Ok(())
    }

    /// A generic local function: its own type parameters with their bounds
    /// and defaults are in scope for its header and body, which are checked
    /// once, as a named generic function's are (`fn.local.declare`). The
    /// written parameters come first, then one anonymous parameter per
    /// `impl Trait` parameter annotation, as a top-level function's
    /// (`types.impl-parameter.anonymous`).
    fn generic_local_fn<'t>(
        &mut self,
        n: NodeRef<'t>,
        gl: Option<NodeRef<'t>>,
        mut parts: ClosureParts<'t>,
        mut form: LocalForm,
        param_nodes: &[NodeRef<'t>],
    ) -> StageResult<()> {
        let src = self.cx.src;
        let toks = &src.parse.tokens;
        let pool = self.pool();
        let in_scope = self.gens.len();
        let in_rows = self.row_gens.len();
        let in_consts = self.const_gens.len();
        let in_impl = self.impl_params.len();
        let first = self.spec.next_gen;
        let mut params = Vec::new();
        let mut nodes = Vec::new();
        let mut generics = Vec::new();
        let mut declared_names = hd_base::HashMap::default();
        let mut past_limit = false;
        for g in gl.iter().flat_map(|gl| gl.children()).filter(|c| {
            matches!(
                c.kind(),
                SyntaxKind::GenericParameter | SyntaxKind::ConstParameter
            )
        }) {
            let Some(gt) = g.name(toks) else {
                continue;
            };
            let sym = src.symbol(gt, self.cx.names.syms);
            // `types.limit.generic-params.error`, on the first one past it.
            // A parameter past the limit is no parameter, costs no further
            // check, and its name binds poison (the item path's rule).
            if usize::from(self.spec.next_gen) >= hd_base::limits::GENERIC_PARAMS as usize {
                if !past_limit {
                    past_limit = true;
                    let msg = format!(
                        "`{}` is generic parameter {} in scope here, past the limit of {} besides lifetimes",
                        src.text(gt),
                        usize::from(self.spec.next_gen) + 1,
                        hd_base::limits::GENERIC_PARAMS,
                    );
                    self.err(Code::TooManyGenericParameters, g, &msg);
                }
                self.gens.push((sym, Ty::POISON));
                continue;
            }
            self.check_prelude_shadow(sym, g);
            // `names.type-param.no-redeclare`: an earlier one of the list.
            let is_const = g.kind() == SyntaxKind::ConstParameter;
            if let Some(was_const) = declared_names.insert(sym, is_const) {
                let kind = if is_const || was_const {
                    "generic"
                } else {
                    "type"
                };
                let msg = format!("`{}` is already a {kind} parameter in scope", src.text(gt));
                self.err(Code::DuplicateBinding, g, &msg);
            }
            let index = self.spec.next_gen;
            self.spec.next_gen_mut().set(index.saturating_add(1));
            // Messages name it as written (`show_ty`).
            self.cx.names.paths.set_param_name(
                hd_base::PathId::from_raw(self.gen_owner.raw()),
                index,
                src.text(gt),
            );
            let p = pool.intern_ty(&TyData::Param(ParamRef {
                owner: self.gen_owner,
                index,
            }));
            self.gens.push((sym, p));
            let mut generic = Generic::plain(sym);
            generic.row = g.direct_token(toks, TokenKind::Dollar).is_some();
            if generic.row {
                self.row_gens.push((
                    sym,
                    hd_types::RowParamRef {
                        owner: self.gen_owner,
                        index,
                    },
                ));
            }
            params.push(p);
            nodes.push(g);
            generics.push(generic);
        }
        // `types.impl-parameter.distinct`: one per occurrence, named by a
        // label no source writes.
        for t in param_nodes
            .iter()
            .filter_map(|p| Src::type_child(*p))
            .filter(|t| t.kind() == SyntaxKind::ImplType)
        {
            let index = self.spec.next_gen;
            self.spec.next_gen_mut().set(index.saturating_add(1));
            self.cx.names.paths.set_param_name(
                hd_base::PathId::from_raw(self.gen_owner.raw()),
                index,
                "impl Trait",
            );
            let p = pool.intern_ty(&TyData::Param(ParamRef {
                owner: self.gen_owner,
                index,
            }));
            let sym = self.cx.names.syms.intern(&format!("<impl:{index}>"));
            self.gens.push((sym, p));
            self.impl_params.push((t.index(), p));
            let mut generic = Generic::plain(sym);
            generic.anonymous = true;
            params.push(p);
            nodes.push(t);
            generics.push(generic);
        }
        // Register every const kind before any bound or header can name it,
        // using the same metadata consumed by ordinary explicit const slots.
        for (position, ((&param, &node), generic)) in
            params.iter().zip(&nodes).zip(&mut generics).enumerate()
        {
            if node.kind() != SyntaxKind::ConstParameter {
                continue;
            }
            let declared = match Src::type_child(node) {
                Some(ty) => self.ty_node(ty)?,
                None => Ty::POISON,
            };
            if let TyData::Prim(prim) = pool.get(declared)
                && !prim.is_float()
            {
                generic.const_type = Some(prim);
                if let TyData::Param(slot) = pool.get(param) {
                    self.const_gens.push((generic.name, slot, prim));
                }
            } else {
                if declared != Ty::POISON {
                    let msg = format!(
                        "const parameter `{}` has type `{}`; expected an integer type, `bool`, `char`, or `string`",
                        self.cx.names.text(generic.name),
                        self.show(declared)
                    );
                    self.err(Code::GenericKindMismatch, node, &msg);
                }
                // Error recovery, not a written const default: dependent
                // arguments and unsolved slots inherit the declaration's error.
                generic.default = Some(Ty::POISON);
                if let Some((_, ty)) = self.gens.get_mut(in_scope + position) {
                    *ty = Ty::POISON;
                }
            }
        }
        let source_scope = self.generic_sources.len();
        self.generic_sources.push(GenericSource {
            owner: self.gen_owner,
            first,
            params: nodes.iter().map(|n| n.index()).collect(),
        });
        // Bounds and defaults, once every parameter has its name. Every
        // bound is in the environment before any written type is checked
        // against one, as rustc builds a `ParamEnv` from all predicates
        // before checking any: `T < Marker[A], A` sees every written
        // bound on `A` (`types.generic.bound`).
        let held = self.header_waits.replace(Vec::new());
        let read = (|| -> StageResult<()> {
            let mut defaulted = false;
            for (position, ((&p, &g), generic)) in
                params.iter().zip(&nodes).zip(&mut generics).enumerate()
            {
                if generic.anonymous {
                    generic.bounds = self.anonymous_bounds(p, g)?;
                    continue;
                }
                if g.kind() == SyntaxKind::ConstParameter {
                    if defaulted {
                        self.err(
                            Code::DefaultOrder,
                            g,
                            "a generic parameter following a default needs a default too",
                        );
                    }
                    continue;
                }
                let mut bs = Vec::new();
                if let Some(bl) = Src::child(g, SyntaxKind::BoundList) {
                    // `parser::ty_bound_trait` rejects `mut` in every bound.
                    for b in bl.children().filter(|c| c.kind() == SyntaxKind::NamedType) {
                        let t = self.ty_node_as(b, NameRole::Trait)?;
                        if matches!(pool.get(t), TyData::TraitValue { .. }) {
                            // `annot.structure.named-positions`.
                            if pool.trait_value(t).map(|(d, _)| d)
                                == Some(self.cx.names.known.structure)
                            {
                                let msg = "`Structure` may be named only inside a template";
                                self.err(Code::StructureOutsideTemplate, b, msg);
                            }
                            self.add_bound(p, t);
                            bs.push(t);
                        }
                    }
                    // `trait.binding.once.error`: two bounds fix one
                    // associated type.
                    let view = hd_resolve::assoc::LookupView {
                        lookup: self.cx.lookup,
                        names: &self.cx.names,
                    };
                    let clashes = hd_resolve::assoc::bound_clashes(pool, &view, p, &bs);
                    for c in clashes {
                        let msg = hd_resolve::assoc::clash_message(&self.cx.names, &c);
                        self.err(Code::DuplicateAssociatedBinding, bl, &msg);
                    }
                    // `T < 'static` (ref.generic.static). A local function
                    // declares no lifetime (reported above), so any other
                    // lifetime is unknown (`types.lifetime.unknown`).
                    for l in bl.direct_tokens() {
                        if toks.kind(l) != TokenKind::Lifetime {
                            continue;
                        }
                        let text = src.text(l);
                        if text == "'static" {
                            let t = pool.bare_trait(self.cx.names.known.static_bound);
                            self.add_bound(p, t);
                            bs.push(t);
                        } else if !gl.iter().flat_map(|gl| gl.children()).any(|d| {
                            d.kind() == SyntaxKind::LifetimeParameter
                                && src.text(d.first_token()) == text
                        }) {
                            let msg = format!(
                                "no lifetime named `{text}` here: declare it in the generic list, as in `['{}]`",
                                &text[1..]
                            );
                            self.diags
                                .error(Code::UnknownLifetime, src.token_span(l), &msg);
                        }
                    }
                }
                generic.bounds = bs;
                let written = Src::child(g, SyntaxKind::TypeDefault)
                    .and_then(|d| d.children().find(|c| c.kind().is_type()));
                if written.is_some() {
                    defaulted = true;
                } else if defaulted {
                    self.err(
                        Code::DefaultOrder,
                        g,
                        "a generic parameter following a default needs a default too",
                    );
                }
                generic.default = match written {
                    Some(d) => {
                        let from =
                            first.saturating_add(u16::try_from(position).unwrap_or(u16::MAX));
                        let saved = self.generic_default_from.replace(from);
                        let checked = self.ty_node(d);
                        self.generic_default_from = saved;
                        let t = checked?;
                        if t != Ty::POISON && matches!(pool.get(t), TyData::Row(_)) != generic.row {
                            self.err(
                                Code::GenericKindMismatch,
                                d,
                                "a generic default has its parameter's type or row kind",
                            );
                            Some(Ty::POISON)
                        } else {
                            Some(t)
                        }
                    }
                    None => None,
                };
            }
            Ok(())
        })();
        let waits = std::mem::replace(&mut self.header_waits, held).unwrap_or_default();
        read?;
        self.check_held_bounds(waits)?;
        parts.generic = Some(LocalGeneric {
            sub: NONE,
            first,
            params,
            generics,
            fn_ty: Ty::POISON,
            const_inputs: None,
            caps: None,
        });
        // `fn.default.eval`: each default is a generic closure of the
        // earlier parameters over the function's type parameters.
        let generic = parts.generic.clone();
        for (i, p) in param_nodes.iter().enumerate() {
            let Some(e) = Self::default_expr(*p) else {
                continue;
            };
            let hidden = self.hidden_default(&form.name, form.names[i]);
            self.default_closure(*p, i, hidden, e, parts.params, generic.clone())?;
            form.defaults[i] = Some(hidden);
        }
        parts.form = Some(form);
        self.generic_closure(n, &mut parts)?;
        self.gens.truncate(in_scope);
        self.row_gens.truncate(in_rows);
        self.const_gens.truncate(in_consts);
        self.impl_params.truncate(in_impl);
        self.generic_sources.truncate(source_scope);
        Ok(())
    }

    /// The bounds of the anonymous parameter `p` of the `impl` annotation
    /// `n`: its written trait and `'static` if written; no `Copy` unless
    /// the trait implies it (`types.impl-parameter.anonymous`,
    /// `ref.copy.generic.explicit`).
    fn anonymous_bounds(&mut self, p: Ty, n: NodeRef<'_>) -> StageResult<Vec<Ty>> {
        let pool = self.pool();
        let mut bounds = Vec::new();
        if let Some(b) = Src::child(n, SyntaxKind::NamedType) {
            let t = self.ty_node_as(b, NameRole::Trait)?;
            if matches!(pool.get(t), TyData::TraitValue { .. }) {
                bounds.push(t);
            }
        }
        // `types.impl-parameter.lifetime`: `impl Trait & 'static`. Any
        // other lifetime is a lifetime variable in a body
        // (`ref.lifetime.not-yet.body`).
        if let Some(l) = n.direct_token(&self.cx.src.parse.tokens, TokenKind::Lifetime) {
            if self.cx.src.text(l) == "'static" {
                bounds.push(pool.bare_trait(self.cx.names.known.static_bound));
            } else {
                self.err(
                    Code::ReferencesNotYetChecked,
                    n,
                    "a lifetime inside a function body is not checked yet",
                );
            }
        }
        for &b in &bounds {
            self.add_bound(p, b);
        }
        Ok(bounds)
    }

    /// The closure of a generic local function, checked once, and its
    /// entry in `local_generics`.
    fn generic_closure(
        &mut self,
        n: NodeRef<'_>,
        parts: &mut ClosureParts<'_>,
    ) -> StageResult<LocalId> {
        let (r, ft, own) = self.closure_with(n, parts, None)?;
        let l = named_closure_binding(own)?;
        let caps = self.closure_caps(r);
        let group_open = self.spec.local_rows.is_some();
        // `closure_with` enters a named generic closure in `local_generics`.
        let g = self.local_generic_entry(l)?;
        g.fn_ty = ft;
        g.const_inputs = None;
        // Inside an open group its captures are known once the group is
        // solved, which sets them.
        g.caps = (!group_open).then_some(caps);
        let sub = g.sub as usize;
        let body = self.b.body_mut();
        body.local_ty[l.idx()] = ft;
        body.sub_flags[sub] |= sub_flags::GENERIC;
        Ok(l)
    }

    /// The entry `closure_with` registers before checking a named generic body.
    pub(crate) fn local_generic_entry(&mut self, l: LocalId) -> StageResult<&mut LocalGeneric> {
        self.spec
            .local_generics_mut()
            .at(&l)
            .ok_or_else(|| invalid_local_closure_metadata("registered generic entry"))
    }

    /// The expression of a parameter's default, if it has one.
    fn default_expr(p: NodeRef<'_>) -> Option<NodeRef<'_>> {
        Src::child(p, SyntaxKind::DefaultValue).and_then(|d| d.children().next())
    }

    /// The name of the hidden local holding a default's closure. It starts
    /// with `_`, which no read is warned about, and has a `.`, which no
    /// name written in source has.
    fn hidden_default(&self, func: &str, param: hd_base::Symbol) -> hd_base::Symbol {
        let p = self.cx.names.text(param).to_owned();
        self.cx.names.syms.intern(&format!("_default.{func}.{p}"))
    }

    /// `fn.default.order-final-function`: after the first parameter with a
    /// default, every following non-vararg parameter has one, but for a
    /// final parameter of function type.
    fn default_order(&mut self, params: &[NodeRef<'_>]) {
        let toks = &self.cx.src.parse.tokens;
        let mut defaulted = false;
        for (i, p) in params.iter().enumerate() {
            if Self::default_expr(*p).is_some() {
                defaulted = true;
                continue;
            }
            let exempt = p.direct_token(toks, TokenKind::Ellipsis).is_some()
                || (i + 1 == params.len()
                    && Src::type_child(*p).is_some_and(|t| t.kind() == SyntaxKind::FunctionType));
            if defaulted && !exempt {
                let name = p.name(toks).map_or("a parameter", |t| self.cx.src.text(t));
                let msg =
                    format!("`{name}` follows a parameter with a default, so it needs one too");
                self.err(Code::DefaultOrder, *p, &msg);
            }
        }
    }

    /// The default of parameter `i`, declared as the closure `hidden` of
    /// the parameters before it. A default is requirement-free
    /// (`fn.default.requirement-free`): it checks like a default body,
    /// and its row is empty.
    fn default_closure<'t>(
        &mut self,
        p: NodeRef<'t>,
        i: usize,
        hidden: hd_base::Symbol,
        expr: NodeRef<'t>,
        params: Option<NodeRef<'t>>,
        generic: Option<LocalGeneric>,
    ) -> StageResult<()> {
        let pool = self.pool();
        let mut parts = ClosureParts {
            params,
            ret: Src::type_child(p),
            row: None,
            body: expr,
            suspends: false,
            name: Some(hidden),
            reassignable: false,
            generic,
            upto: Some(i),
            form: None,
        };
        let saved = self.forbidden.replace("a default or fact expression");
        let saved_depth = std::mem::replace(&mut self.default_depth, self.suspends.len() + 1);
        let checked = if parts.generic.is_some() {
            self.generic_closure(p, &mut parts)
        } else {
            self.closure_with(p, &parts, None).and_then(|(r, ft, own)| {
                let l = named_closure_binding(own)?;
                self.b.body_mut().local_ty[l.idx()] = ft;
                self.set_local(l, r, p.index());
                Ok(l)
            })
        };
        self.forbidden = saved;
        self.default_depth = saved_depth;
        let l = checked?;
        if let Some(lends) = self.default_lends.remove(&p.index()) {
            self.default_lends_local.insert(l, lends);
        }
        let ft = self.b.local_ty(l);
        if let TyData::Fn { row, .. } = pool.get(self.infer.resolve(pool, ft))
            && row != hd_types::RowId::EMPTY
        {
            self.err(
                Code::RequirementInDefault,
                expr,
                "a default cannot use a provider",
            );
        }
        Ok(())
    }

    /// Captures outer local `l` into the closure of sub `mark`, open or
    /// closed. A closed closure's capture list moves to the end of the
    /// body's captures with `l` after it. A local function group learns
    /// such a capture only once it is solved ([`Ck::finish_local_rows`]).
    pub(crate) fn capture_late(&mut self, mark: hd_tir::ir::SubMark, late: &[(usize, LocalId)]) {
        if self.subs.iter().any(|s| s.mark == mark) {
            for &(_, l) in late {
                self.b.capture(mark, l);
            }
            return;
        }
        let sub = mark.sub().raw();
        let body = self.b.body_mut();
        let Some(at) = (0..body.len()).rev().find_map(|i| {
            (body.tags[i] == Tag::Closure
                && body.data[i][0] == sub
                && body.record(body.data[i][1]).len() == 2)
                .then_some(body.data[i][1] as usize)
        }) else {
            return;
        };
        let (start, len) = (body.extra[at + 1] as usize, body.extra[at + 2] as usize);
        let had = body.cap_local[start..start + len].to_vec();
        // The order the captures would have had: before its `i`th
        // capture, the late ones of each use it had made `i` captures at.
        let mut caps: Vec<LocalId> = Vec::with_capacity(had.len() + late.len());
        for i in 0..=had.len() {
            for &(_, l) in late.iter().filter(|(k, _)| *k == i) {
                if !caps.contains(&l) {
                    caps.push(l);
                }
            }
            if let Some(&l) = had.get(i)
                && !caps.contains(&l)
            {
                caps.push(l);
            }
        }
        if caps == had {
            return;
        }
        let moved = body.cap_local.len();
        body.cap_local.extend_from_slice(&caps);
        // ruled out: a body's capture count fits the u32 its records hold,
        // as `TirBuilder::close_sub` writes them.
        body.extra[at + 1] = u32::try_from(moved).unwrap_or(u32::MAX);
        body.extra[at + 2] = u32::try_from(caps.len()).unwrap_or(u32::MAX);
        // A value of the closure's own type made before holds its new
        // captures once the group's solution is given to the body.
        let tys: Vec<Ty> = caps.iter().map(|l| body.local_ty[l.idx()]).collect();
        let tys = self.pool().list(&tys);
        self.spec.solved_captures_mut().insert(sub, tys);
    }

    /// The outer locals the closure `r` captures.
    pub(crate) fn closure_caps(&mut self, r: Ref) -> Vec<LocalId> {
        let body = self.b.body_mut();
        let Some(i) = r.as_inst() else {
            return Vec::new();
        };
        let rec = body.record(body.data[i.0 as usize][1]);
        let (start, len) = (rec[0] as usize, rec[1] as usize);
        body.cap_local[start..start + len].to_vec()
    }

    /// A use of the generic local function named by local `l`: its type
    /// arguments, the written ones and fresh variables after them, which
    /// the use solves by the end of its statement (`fn.type.generic.*`),
    /// and a closure of its body at them over its captures.
    pub(crate) fn local_generic_value(
        &mut self,
        l: LocalId,
        explicit: &[Ty],
        n: NodeRef<'_>,
    ) -> (Ref, Ty) {
        match self.local_generic_vars(l, explicit, n, false) {
            Some(vars) => self.local_generic_inst(l, &vars, n),
            None => (Ref(NONE), Ty::NEVER),
        }
    }

    /// The type arguments of a use of the generic local function `l`.
    pub(crate) fn local_generic_vars(
        &mut self,
        l: LocalId,
        explicit: &[Ty],
        n: NodeRef<'_>,
        from_call: bool,
    ) -> Option<Vec<Ty>> {
        if self.read_local_result(l) {
            return None;
        }
        let g = self.spec.local_generics.get(&l).cloned()?;
        let pool = self.pool();
        // `types.impl-parameter.explicit`: the anonymous parameters, last,
        // take no written argument.
        let written = g.generics.iter().filter(|g| !g.anonymous).count();
        if explicit.len() > written {
            let msg = format!(
                "{} type arguments are written, but the function takes {written}",
                explicit.len(),
            );
            self.err(Code::ArgumentCount, n, &msg);
        }
        self.check_fn_targ_kinds(&g.generics, explicit, n);
        let mut vars: Vec<Ty> = (0..g.params.len())
            .map(|i| {
                explicit
                    .get(i)
                    .filter(|_| i < written)
                    .copied()
                    .unwrap_or_else(|| self.infer.fresh(pool, VarKind::General))
            })
            .collect();
        if from_call
            && g.generics
                .iter()
                .skip(explicit.len())
                .any(|g| g.const_type.is_some())
            && let TyData::Fn { params, .. } = pool.get(g.fn_ty)
        {
            crate::work::scan_work(1);
            let named = if let Some(named) = &g.const_inputs {
                std::sync::Arc::clone(named)
            } else {
                let (named, stable) = self.const_input_slots(
                    g.generics.len(),
                    pool.list_items(params).iter().copied(),
                    (self.gen_owner, g.first),
                );
                let named: std::sync::Arc<[bool]> = named.into();
                if stable && let Some(g) = self.spec.local_generics_mut().at(&l) {
                    g.const_inputs = Some(std::sync::Arc::clone(&named));
                }
                named
            };
            self.unsolvable_const_slots(&g.generics, &named, explicit.len(), &mut vars, n);
        }
        let (owner, first) = (self.gen_owner, g.first);
        let inst = |t: Ty| {
            pool.subst(t, &|p: ParamRef| {
                let k = usize::from(p.index.checked_sub(first)?);
                (p.owner == owner).then(|| vars.get(k).copied()).flatten()
            })
        };
        for (i, &v) in vars.iter().enumerate() {
            if i >= explicit.len() || matches!(pool.get(v), TyData::Infer(_)) {
                let generic = &g.generics[i];
                let d = generic.default.map(inst).or_else(|| {
                    generic
                        .row
                        .then(|| pool.intern_ty(&TyData::Row(hd_types::RowId::EMPTY)))
                });
                self.defer(Deferred::RefParam(v, d, n.index()));
            }
            for &b in &g.generics[i].bounds {
                if let TyData::TraitValue {
                    def: trait_, args, ..
                } = pool.get(inst(b))
                {
                    self.note_impl_use(trait_, None);
                    self.defer_goal(PendingGoal {
                        operand: hd_tir::ir::Ref(hd_tir::ir::NONE),
                        result: hd_tir::ir::Ref(hd_tir::ir::NONE),
                        report: None,
                        region_source: None,
                        tref: TraitRef {
                            trait_,
                            self_ty: v,
                            args,
                        },
                        at: n.index(),
                        kind: Waiting::Bound {
                            code: Code::UnsatisfiedTraitBound,
                            method: hd_base::DefId::NONE,
                            context_bound: hd_types::Ty::VOID,
                        },
                    });
                }
            }
        }
        Some(vars)
    }

    /// Fill defaults after the call's arguments and expected result have
    /// solved their variables, before checking its instantiated row.
    pub(crate) fn local_call_defaults(&mut self, l: LocalId, vars: &[Ty]) {
        let Some(g) = self.spec.local_generics.get(&l) else {
            return;
        };
        let pool = self.pool();
        let inst = |t: Ty| {
            pool.subst(t, &|p: ParamRef| {
                let k = usize::from(p.index.checked_sub(g.first)?);
                (p.owner == self.gen_owner)
                    .then(|| vars.get(k).copied())
                    .flatten()
            })
        };
        for (generic, &v) in g.generics.iter().zip(vars) {
            if !self.unsolved(v) {
                continue;
            }
            let default = generic.default.map(inst).or_else(|| {
                generic
                    .row
                    .then(|| pool.intern_ty(&TyData::Row(hd_types::RowId::EMPTY)))
            });
            if let Some(default) = default {
                let _ = self.infer.unify(pool, v, default);
            }
        }
    }

    /// A closure of the generic local function `l` at `vars`.
    pub(crate) fn local_generic_inst(
        &mut self,
        l: LocalId,
        vars: &[Ty],
        n: NodeRef<'_>,
    ) -> (Ref, Ty) {
        let Some(g) = self.spec.local_generics.get(&l).cloned() else {
            return (Ref(NONE), Ty::NEVER);
        };
        let pool = self.pool();
        let (owner, first) = (self.gen_owner, g.first);
        let ft = self.local_row_inst(
            self.infer.resolve(pool, g.fn_ty),
            owner,
            first,
            vars,
            n.index(),
        );
        // Its captures cross every closure open around this use; inside
        // its own body they are its own.
        match &g.caps {
            Some(caps) => {
                for &c in caps {
                    self.note_capture(c);
                }
            }
            None => {
                self.local_generic_use(g.sub);
            }
        }
        let list = pool.list(vars);
        let rec = self.b.words_record(&[0, 0, u32::from(first), list.0]);
        (self.b.emit(Tag::Closure, g.sub, rec, ft, n.index()), ft)
    }

    /// A read of outer local `l` that creates no value: it is captured
    /// into every open closure it crosses.
    fn note_capture(&mut self, l: LocalId) {
        let Some(depth) = self
            .scopes
            .iter_rev()
            .find_map(|(d, m)| m.values().any(|v| *v == l).then_some(d))
        else {
            return;
        };
        let mut captured = false;
        for s in &self.subs {
            if s.depth > depth {
                self.b.capture(s.mark, l);
                captured = true;
            }
        }
        self.add_flags(l, local_flags::READ);
        if captured {
            self.add_flags(l, local_flags::CAPTURED);
        }
    }
}

/// A named closure's binding, which its producer creates before its body.
pub fn named_closure_binding(own: Option<LocalId>) -> StageResult<LocalId> {
    own.ok_or_else(|| invalid_local_closure_metadata("named closure binding"))
}

#[cold]
fn invalid_local_closure_metadata(needed: &str) -> NotImplemented {
    NotImplemented::bug(Stage::Body, format!("local closure requires {needed}"))
}
