//! Function facts (annotations, "Function Facts"): the values a module-level
//! function's decorators attach, read by `facts_of(f)`.
//!
//! Each such function gets one hidden body, `Facts { items: [...] }`, that
//! evaluates its decorators in source order as ordinary code of the
//! function's module (`annot.decorator.facts-of`, `annot.facts-of.result.compiler-decorators.v2`).
//! A decorator call is its call; a bare name of a function whose
//! parameters all have defaults calls it
//! (`annot.decorator.bare-call-defaults`); a literal is its value. `facts_of(f)` is a `DefaultCall` of that body, so the argument is
//! never evaluated (`annot.facts-of.target`).
//!
//! A value of a typed fact type is checked where it attaches ("Member-Typed
//! Facts"): the fact type's pattern is matched against the target's type,
//! as a call infers its type arguments from its one argument, and the value
//! then checks like `let f: D[A] = v`. Every error is reported once, at the
//! decorator or member-line element.

use hd_base::{DefId, HashMap, NotImplemented, Stage, StageResult};
use hd_diag::{Code, DiagBuf};
use hd_intern::PathKind;
use hd_resolve::facts::{callee_of, fact_lines as resolved_fact_lines, name_path};
use hd_resolve::iface::{LITERAL_PREFIX, LITERAL_SUFFIX};
use hd_resolve::{Head, HeadKind, Item, ItemData};
use hd_syntax::{NodeRef, SyntaxKind};
use hd_tir::Body;
use hd_tir::ir::{BodyKind, Coercion, NONE, Ref, Tag};
use hd_types::AdtId;
use hd_types::solver::TraitRef;
use hd_types::{ParamRef, RowId, Ty, TyData, TyList, VarKind};

use crate::body::{BodyCx, Ck, ExpectPosition, is_out_of_fuel, new_ck, too_complex};
use crate::call::Args;
use crate::fnref::PathOwner;
use crate::structure::{FactLines, Slot};
use crate::trial::Settle;
use crate::ty::Named;

/// The first field type of std's resolved `Facts` declaration.
/// Every build loads std; malformed known-item metadata is an internal error.
pub fn facts_items(item: Option<&Item>) -> StageResult<Ty> {
    let items = match item.map(|item| &item.data) {
        Some(ItemData::Struct(fields, _)) => fields.first().map(|field| field.ty),
        _ => None,
    };
    items.ok_or_else(|| {
        NotImplemented::bug(
            Stage::Body,
            "stdpack Facts requires a resolved struct with its items field first",
        )
    })
}

/// `Facts` and the list its `items` share: the field is a `*List` every
/// copy of the `Facts` reads (`annot.structure.reference-facts`).
fn facts_types(cx: &BodyCx<'_>) -> StageResult<(Ty, Ty)> {
    let facts = cx.names.known.facts;
    let pool = cx.names.pool;
    let items = match pool.get(facts_items(cx.lookup.item(facts))?) {
        TyData::Ref { inner, .. } => inner,
        other => pool.intern_ty(&other),
    };
    let ty = pool.intern_ty(&TyData::Adt(AdtId::Declared(facts), TyList::EMPTY));
    Ok((ty, items))
}

/// The declaration the path expression `e` names, under its call and
/// type-argument wrappers ([`hd_resolve::facts::name_path`]).
fn expression_def(cx: &BodyCx<'_>, e: NodeRef<'_>) -> Option<DefId> {
    path_def(cx, e, &name_path(&cx.src, callee_of(e)?))
}

/// The declaration the names `path`, written at `at`, reach.
fn path_def(cx: &BodyCx<'_>, at: NodeRef<'_>, path: &[&str]) -> Option<DefId> {
    hd_resolve::facts::path_def(
        &cx.names,
        cx.scope_at(cx.src.span(at).lo),
        &|module, name| {
            cx.lookup
                .ifaces
                .iter()
                .find_map(|f| f.export(module, name))
                .map(|e| e.def)
        },
        path,
    )
}

/// A decorator's resolved declaration, including a qualified path.
pub(crate) fn decorator_def(cx: &BodyCx<'_>, d: NodeRef<'_>) -> Option<DefId> {
    path_def(cx, d, &name_path(&cx.src, callee_of(d.children().next()?)?))
}

/// The variant of `expected_owner` that the path expression `e` names.
fn expression_variant_def(cx: &BodyCx<'_>, e: NodeRef<'_>, expected_owner: DefId) -> Option<DefId> {
    let mut path = name_path(&cx.src, callee_of(e)?);
    let variant = path.pop()?;
    (path_def(cx, e, &path)? == expected_owner)
        .then(|| cx.names.member(expected_owner, PathKind::Variant, variant))
}

/// The literal marker of a decorator, by its resolved declaration.
pub(crate) fn literal_marker(cx: &BodyCx<'_>, d: NodeRef<'_>) -> Option<u8> {
    let def = decorator_def(cx, d)?;
    if def == cx.names.known.num_suffix {
        Some(LITERAL_SUFFIX)
    } else if def == cx.names.known.str_prefix {
        Some(LITERAL_PREFIX)
    } else {
        None
    }
}

/// Whether `n` is a path of names, as `a.b.c`, and not a method chain.
fn is_path(n: NodeRef<'_>) -> bool {
    match n.kind() {
        SyntaxKind::NameExpr => true,
        SyntaxKind::FieldExpr | SyntaxKind::PathExpr => n.children().next().is_some_and(is_path),
        _ => false,
    }
}

/// The decorator expressions that attach values, with literal markers and
/// std's `inline`, `cold` and `annotate` filtered by resolved identity
/// (`annot.inline.recognized`, `annot.facts-of.result.compiler-decorators.v2`).
pub(crate) fn fact_lines<'t>(cx: &BodyCx<'t>, node: NodeRef<'t>) -> Vec<NodeRef<'t>> {
    let known = &cx.names.known;
    let markers = [
        known.num_suffix,
        known.str_prefix,
        known.inline,
        known.cold,
        known.allocator,
        known.annotate,
    ];
    resolved_fact_lines(&cx.src, node, |d| {
        decorator_def(cx, d).is_some_and(|def| markers.contains(&def))
    })
}

/// Checks the facts body of the module-level function `owner`, whose
/// declaration is `node`; a typed fact checks against the function's
/// signature type (`annot.typed-fact.declared-type`).
pub fn check_facts(
    cx: &BodyCx<'_>,
    owner: DefId,
    node: NodeRef<'_>,
    diags: &mut DiagBuf,
) -> StageResult<Body> {
    let def = cx.names.member(owner, PathKind::Hidden, "facts");
    let sources: Vec<FactSource<'_>> = fact_lines(cx, node)
        .into_iter()
        .map(FactSource::Value)
        .collect();
    let label = cx
        .lookup
        .item(owner)
        .map_or_else(String::new, |item| cx.names.text(item.name).to_owned());
    let key = crate::ported::Key {
        def,
        part: crate::ported::Part::Facts,
        node: node.index(),
    };
    if let Some(body) = crate::ported::facts(cx, key, Some(&label), diags)? {
        return Ok(body);
    }
    check_fact_list(
        cx,
        (owner, def),
        &sources,
        (FactTarget::Fn, &label),
        node,
        diags,
    )
}

/// Where one fact, or a list of facts, of a `Facts` value is written.
#[derive(Clone, Copy)]
pub enum FactSource<'t> {
    /// A decorator line's expression: the one value it attaches
    /// (`annot.decorator.bare-call-defaults` included).
    Value(NodeRef<'t>),
    /// A member line's right side: a list of facts (`annot.line.right-typed`).
    List(NodeRef<'t>),
    /// The facts that another facts body builds, called at these instance
    /// arguments: the declaration facts that the member lines of a block
    /// in another module of a REPL session edit, whose nodes are in that
    /// other module's source.
    Body(DefId, TyList),
}

/// The target a list of facts attaches to, which a typed fact's pattern
/// is matched against (`annot.typed-fact.targets`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FactTarget {
    /// The module-level function that owns the body: its signature type.
    Fn,
    /// A field or payload member of this type, as declared, in the body
    /// owner's scope.
    Field(Ty),
    /// Any other target, where a typed fact is a `decorator-target-kind`
    /// error the resolver reports: it is left out.
    Other,
}

/// Checks the body `def` that builds one `Facts` value from `sources`, in
/// order, as ordinary code of `owner`'s module (`annot.fact.read`,
/// `annot.structure.reference-facts`); `at` is the node its value is
/// reported at. The body is a `Fact` body: the program evaluates it once,
/// on the first read (`annot.fact.eval.lazy`), and a panic in it names
/// `label`, what the facts are attached to (`annot.fact.eval.panic-runtime`).
/// A list that runs out of fuel is one `item-too-complex` on the decorated
/// item `at`, and a poison body (`too_complex`).
pub fn check_fact_list(
    cx: &BodyCx<'_>,
    (owner, def): (DefId, DefId),
    sources: &[FactSource<'_>],
    (target, label): (FactTarget, &str),
    at: NodeRef<'_>,
    diags: &mut DiagBuf,
) -> StageResult<Body> {
    match fact_list_steps(cx, (owner, def), sources, (target, label), at, diags) {
        Err(e) if is_out_of_fuel(&e) => {
            let mut body = too_complex(cx, (def, BodyKind::Fact), at, diags)?;
            body.label = label.into();
            Ok(body)
        }
        r => r,
    }
}

fn fact_list_steps(
    cx: &BodyCx<'_>,
    (owner, def): (DefId, DefId),
    sources: &[FactSource<'_>],
    (target, label): (FactTarget, &str),
    at: NodeRef<'_>,
    diags: &mut DiagBuf,
) -> StageResult<Body> {
    let names = &cx.names;
    let pool = names.pool;
    let (facts_ty, items_ty) = facts_types(cx)?;
    let trait_value = pool.bare_trait(names.known.inspectable);
    let local = hd_types::LocalPool::new();
    let mut ck = new_ck(
        cx,
        &local,
        owner,
        def,
        BodyKind::Default,
        (facts_ty, RowId::EMPTY),
        diags,
    );
    let blk = ck.b.open_block();
    let mut refs = Vec::new();
    // The positions of `refs` that hold a whole list of facts, which the
    // list of facts spreads in place.
    let mut spreads = Vec::new();
    for source in sources {
        let (values, single) = match *source {
            FactSource::Value(e) => (vec![e], true),
            FactSource::List(e) if e.kind() == SyntaxKind::ListExpr => {
                (e.children().collect(), false)
            }
            // A list expression other than a literal: its facts are known
            // when the body runs (`annot.line.right-typed`).
            FactSource::List(e) => {
                ck.move_to(cx.src.span(e).lo);
                if let Some(r) = ck.fact_list(e, Code::InvalidMemberLine, items_ty)? {
                    spreads.push(u32::try_from(refs.len()).unwrap_or(0));
                    refs.push(r);
                }
                continue;
            }
            // Another body's facts, spread in place: a call of it, like
            // the `Structure`'s own, and its items.
            FactSource::Body(def, targs) => {
                let a = ck.b.refs_record(&[Ref(def.raw()), Ref(targs.0)]);
                let earlier = ck.b.call_args_record(&[], hd_tir::ir::Providers::None);
                let call =
                    ck.b.emit(Tag::DefaultCall, a, earlier, facts_ty, at.index());
                let items = ck.shared_facts_list(call, items_ty, at)?;
                spreads.push(u32::try_from(refs.len()).unwrap_or(0));
                refs.push(items);
                continue;
            }
        };
        for e in values {
            // `parser::list` makes a comprehension `ComprehensionExpr`,
            // handled as a whole expression above, never a ListExpr child.
            ck.move_to(cx.src.span(e).lo);
            if e.kind() == SyntaxKind::SpreadExpr {
                let [operand] = e.parts();
                ck.move_to(cx.src.span(operand).lo);
                if let Some(r) = ck.fact_list(operand, Code::TypeMismatch, items_ty)? {
                    spreads.push(u32::try_from(refs.len()).unwrap_or(0));
                    refs.push(r);
                }
                continue;
            }
            if let Some(fact) = ck.typed_fact_of(e, single)? {
                let optional_payload = matches!(target, FactTarget::Field(_));
                let Some(target) = ck.fact_target(target, owner)? else {
                    continue;
                };
                // The value is `D[A]`, which need not be inspectable (a
                // function type in `A`): it is erased to the item type
                // without the conversion's bound, as `Facts` holds any
                // value (`annot.metadata.reference-storage`).
                if let Some((r, t)) = ck.typed_fact(fact, e, target, single, optional_payload)? {
                    let (r, t) = ck.new_object_ref(r, t, false, e);
                    refs.push(ck.build_dyn_ref(
                        r,
                        t,
                        trait_value,
                        false,
                        Coercion::RefToTraitValue,
                        e,
                    ));
                }
                continue;
            }
            let (r, t) = if single {
                ck.fact_value(e, None)?
            } else {
                ck.expr(e, None)?
            };
            let (r, t) = ck.new_object_ref(r, t, false, e);
            refs.push(ck.build_dyn_ref(r, t, trait_value, false, Coercion::RefToTraitValue, e));
        }
    }
    let parts: Vec<(Ref, bool)> = (refs.iter().enumerate())
        .map(|(k, &r)| (r, spreads.contains(&u32::try_from(k).unwrap_or(0))))
        .collect();
    let list = ck.list_of_parts(&parts, items_ty, at)?;
    let value = ck.facts_of_list(list, (facts_ty, items_ty), at);
    let root = ck.b.close_block(blk, Some(value), facts_ty, at.index());
    let mut body = ck.finish_body(root)?;
    body.kind = BodyKind::Fact;
    body.label = label.into();
    Ok(body)
}

fn expression_arguments<'t>(
    cx: &BodyCx<'t>,
    call: NodeRef<'t>,
) -> Vec<(Option<String>, NodeRef<'t>)> {
    let Some(list) = hd_resolve::Src::child(call, SyntaxKind::ArgumentList) else {
        return Vec::new();
    };
    list.children()
        .filter_map(|arg| match arg.kind() {
            SyntaxKind::Argument | SyntaxKind::NamedArgument => {
                let name = (arg.kind() == SyntaxKind::NamedArgument)
                    .then(|| cx.src.first_ident(arg).map(|t| cx.src.text(t).to_owned()))
                    .flatten();
                arg.children().next().map(|value| (name, value))
            }
            _ => None,
        })
        .collect()
}

fn expression_fact_type(cx: &BodyCx<'_>, owner: DefId, value: NodeRef<'_>) -> Option<Ty> {
    let def = cx
        .names
        .member(owner, PathKind::Hidden, "enum tagging check");
    let local = hd_types::LocalPool::new();
    let mut scratch = DiagBuf::default();
    let mut ck = new_ck(
        cx,
        &local,
        owner,
        def,
        BodyKind::Default,
        (Ty::VOID, RowId::EMPTY),
        &mut scratch,
    );
    ck.move_to(cx.src.span(value).lo);
    ck.fact_type(value, (FactTarget::Other, owner), true)
}

fn renamed(source: &str, style: Option<&str>) -> String {
    match style {
        Some("Uppercase" | "ScreamingSnakeCase") => source.to_ascii_uppercase(),
        Some("KebabCase") => source.replace('_', "-"),
        Some("ScreamingKebabCase") => source.to_ascii_uppercase().replace('_', "-"),
        Some("PascalCase" | "CamelCase") => {
            let camel = style == Some("CamelCase");
            let mut out = String::new();
            let mut first_word = true;
            for word in source.split('_') {
                let mut chars = word.chars();
                let Some(first) = chars.next() else { continue };
                if camel && first_word {
                    out.push(first.to_ascii_lowercase());
                } else {
                    out.push(first.to_ascii_uppercase());
                }
                out.extend(chars);
                first_word = false;
            }
            out
        }
        _ => source.to_owned(),
    }
}

fn internal_payload_allowed(cx: &BodyCx<'_>, mut ty: Ty) -> bool {
    loop {
        match cx.names.pool.get(ty) {
            TyData::Ref { inner, .. } => ty = inner,
            TyData::Adt(AdtId::Declared(def), args) if def == cx.names.known.map => {
                return cx.names.pool.list_items(args).first().copied() == Some(Ty::STRING);
            }
            TyData::Adt(AdtId::Declared(def), _) if def == cx.names.known.list => return false,
            TyData::Adt(AdtId::Declared(def), _) => {
                return matches!(
                    cx.lookup.item(def),
                    Some(item) if matches!(&item.data, ItemData::Struct(_, _))
                );
            }
            _ => return false,
        }
    }
}

#[derive(Clone, Copy)]
struct WrittenFact<'t> {
    owner: DefId,
    node: NodeRef<'t>,
}

fn fact_owner(
    cx: &BodyCx<'_>,
    node: NodeRef<'_>,
    declaration: DefId,
    traitless: Option<&Head<'_>>,
    view: Option<&Head<'_>>,
) -> DefId {
    let span = cx.src.span(node);
    view.into_iter()
        .chain(traitless)
        .filter(|head| {
            let block = cx.src.span(head.node);
            block.lo <= span.lo && span.hi <= block.hi
        })
        .map(|head| head.def)
        .next()
        .unwrap_or(declaration)
}

fn written_facts<'t>(
    cx: &BodyCx<'t>,
    sources: &[FactSource<'t>],
    declaration: DefId,
    traitless: Option<&Head<'t>>,
    view: Option<&Head<'t>>,
) -> Vec<WrittenFact<'t>> {
    let mut out = Vec::new();
    for source in sources {
        match *source {
            FactSource::Value(node) => out.push(WrittenFact {
                owner: fact_owner(cx, node, declaration, traitless, view),
                node,
            }),
            FactSource::List(list) if list.kind() == SyntaxKind::ListExpr => {
                let owner = fact_owner(cx, list, declaration, traitless, view);
                out.extend(
                    list.children()
                        .filter(|node| node.kind() != SyntaxKind::SpreadExpr)
                        .map(|node| WrittenFact { owner, node }),
                );
            }
            FactSource::List(_) | FactSource::Body(..) => {}
        }
    }
    out
}

fn data_field<'t>(cx: &BodyCx<'t>, value: NodeRef<'t>, name: &str) -> Option<NodeRef<'t>> {
    (value.kind() == SyntaxKind::DataExpr)
        .then(|| {
            value.children().find_map(|field| {
                (field.kind() == SyntaxKind::DataFieldInit
                    && cx
                        .src
                        .first_ident(field)
                        .is_some_and(|token| cx.src.text(token) == name))
                .then(|| field.children().next())
                .flatten()
            })
        })
        .flatten()
}

fn concrete_fact(cx: &BodyCx<'_>, value: WrittenFact<'_>, expected: DefId) -> bool {
    matches!(
        expression_fact_type(cx, value.owner, value.node).map(|ty| cx.names.pool.get(ty)),
        Some(TyData::Adt(AdtId::Declared(def), _)) if def == expected
    )
}

fn rename_argument<'t>(
    cx: &BodyCx<'t>,
    value: WrittenFact<'t>,
    constructor: DefId,
) -> Option<NodeRef<'t>> {
    if expression_def(cx, value.node) == Some(constructor) {
        expression_arguments(cx, value.node)
            .first()
            .map(|(_, argument)| *argument)
    } else {
        data_field(cx, value.node, "name")
    }
}

fn rename_name(
    cx: &BodyCx<'_>,
    value: WrittenFact<'_>,
    rename: DefId,
    constructor: DefId,
    diags: &mut DiagBuf,
) -> Option<String> {
    if !concrete_fact(cx, value, rename) {
        return None;
    }
    let argument = rename_argument(cx, value, constructor);
    let Some(argument) = argument else {
        diags.error(
            Code::EnumTagNameNotStatic,
            cx.src.span(value.node),
            "a tagged enum member rename must be a string literal",
        );
        return None;
    };
    let Some(name) = crate::expr::literal_text(&cx.src, argument) else {
        diags.error(
            Code::EnumTagNameNotStatic,
            cx.src.span(argument),
            "a tagged enum member rename must be a string literal",
        );
        return None;
    };
    Some(name)
}

fn rename_style_argument<'t>(
    cx: &BodyCx<'t>,
    value: WrittenFact<'t>,
    constructor: DefId,
) -> Option<NodeRef<'t>> {
    if expression_def(cx, value.node) == Some(constructor) {
        expression_arguments(cx, value.node)
            .first()
            .map(|(_, argument)| *argument)
    } else {
        data_field(cx, value.node, "style")
    }
}

fn rename_style_value(
    cx: &BodyCx<'_>,
    value: WrittenFact<'_>,
    rename_all: DefId,
    constructor: DefId,
    rename_case: DefId,
) -> Option<String> {
    if !concrete_fact(cx, value, rename_all) {
        return None;
    }
    static_style(cx, value, constructor, rename_case)
}

fn static_style(
    cx: &BodyCx<'_>,
    value: WrittenFact<'_>,
    constructor: DefId,
    rename_case: DefId,
) -> Option<String> {
    let style = rename_style_argument(cx, value, constructor)?;
    (style.kind() == SyntaxKind::VariantExpr
        || expression_variant_def(cx, style, rename_case).is_some())
    .then(|| {
        cx.src
            .tokens(style)
            .filter(|token| cx.src.tkind(*token) == Some(hd_syntax::TokenKind::Ident))
            .last()
            .map(|token| cx.src.text(token).to_owned())
    })
    .flatten()
}

pub(crate) fn static_naming(
    cx: &BodyCx<'_>,
    owner: DefId,
    node: NodeRef<'_>,
    def: DefId,
) -> crate::dupfacts::Naming {
    use crate::dupfacts::Naming;
    let value = WrittenFact { owner, node };
    let known = cx.names.known;
    let name = if def == known.rename_type {
        rename_argument(cx, value, known.rename)
            .and_then(|arg| crate::expr::literal_text(&cx.src, arg))
    } else {
        static_style(cx, value, known.rename_all, known.rename_case)
    };
    name.map_or(Naming::Dynamic, Naming::Static)
}

/// One effective trait view at a time. Each named payload has its own
/// key space, and only a field that emits its own key can collide.
/// cost: one lookup per member and one insertion per static key, linear
/// in the number of members and the bytes of their names.
pub(crate) fn check_wire_names(
    cx: &BodyCx<'_>,
    opt: &crate::derive::OptIn,
    decl: NodeRef<'_>,
    types: &crate::SlotTypes,
    diags: &mut DiagBuf,
) {
    use crate::dupfacts::Naming;
    use std::borrow::Cow;
    // Distinct source identifiers are already checked. Most derivations
    // have no naming facts and need neither a site table nor a key set.
    if !types
        .values()
        .any(|f| matches!(f.naming, Naming::Static(_)))
    {
        return;
    }
    let Some(item) = cx.lookup.item(opt.data) else {
        return;
    };
    let Some(container) = types.get(&Slot::Type) else {
        return;
    };
    let sites = crate::structure::member_sites(item, decl);
    let mut seen = HashMap::default();
    for member in &opt.members {
        let (v, m) = member.place;
        let Some(facts) = types.get(&Slot::Member(v, m)) else {
            continue;
        };
        if member.positional || facts.no_key || facts.opaque {
            continue;
        }
        let name = member.label.rsplit('.').next().unwrap_or(&member.label);
        let wire = match &facts.naming {
            Naming::Static(s) => Cow::Borrowed(s.as_str()),
            Naming::Dynamic => continue,
            Naming::Absent => match &container.naming {
                Naming::Static(style) => Cow::Owned(renamed(name, Some(style))),
                Naming::Dynamic => continue,
                Naming::Absent if container.opaque => continue,
                Naming::Absent => Cow::Borrowed(name),
            },
        };
        let key = (v, wire);
        let Some(first) = seen.get(&key) else {
            seen.insert(key, name);
            continue;
        };
        if let Some((node, _)) = sites.get(v).and_then(|(_, fields)| fields.get(m)) {
            let wire = &key.1;
            let site = node
                .name(&cx.src.parse.tokens)
                .map_or_else(|| cx.src.span(*node), |name| cx.src.token_span(name));
            diags.error(Code::DuplicateWireName, site, &format!(
                "fields `{first}` and `{name}` both use the wire name `{wire}` when deriving {}",
                cx.names.display_name(opt.trait_)
            ));
        }
    }
}

/// Validates std.encoding's internal and adjacent enum shapes against the
/// declaration facts after its no-trait metadata block has edited them
/// (`std-serde.enum-tagging.*`).
fn check_enum_tagging(
    cx: &BodyCx<'_>,
    item: &hd_resolve::Item,
    decl: NodeRef<'_>,
    traitless: Option<&Head<'_>>,
    view: Option<&Head<'_>>,
    tagging_facts: &FactLines<'_>,
    view_facts: &FactLines<'_>,
    declaration_checks: bool,
    diags: &mut DiagBuf,
) {
    let ItemData::Enum { variants, .. } = &item.data else {
        return;
    };
    let tagging = cx.names.known.enum_tagging;
    let tag = cx.names.known.tag;
    let untagged = cx.names.known.untagged;
    let internal_variant = cx.names.member(tagging, PathKind::Variant, "Internal");
    let adjacent_variant = cx.names.member(tagging, PathKind::Variant, "Adjacent");
    let untagged_variant = cx.names.member(tagging, PathKind::Variant, "Untagged");
    let type_sources = tagging_facts
        .slots()
        .into_iter()
        .find_map(|(slot, sources)| (slot == Slot::Type).then_some(sources))
        .unwrap_or_default();
    let type_values = written_facts(cx, type_sources, item.def, traitless, None);
    let mut tag_value = None;
    for value in &type_values {
        match expression_def(cx, value.node) {
            Some(def) if def == tag => {
                tag_value = Some(*value);
                break;
            }
            Some(def) if def == untagged => return,
            // ruled out: any other item, or a value naming none, is not a tagging fact; items are
            // an open set of definitions.
            _ => {}
        }
        if !concrete_fact(cx, *value, tagging) {
            continue;
        }
        match expression_variant_def(cx, value.node, tagging) {
            Some(def) if def == internal_variant || def == adjacent_variant => {
                tag_value = Some(*value);
                break;
            }
            Some(def) if def == untagged_variant => return,
            _ => {
                if declaration_checks {
                    diags.error(
                        Code::EnumTagNameNotStatic,
                        cx.src.span(value.node),
                        "enum tagging must use `tag`, `untagged`, or an `EnumTagging` variant directly",
                    );
                }
                return;
            }
        }
    }
    let Some(tag_value) = tag_value else {
        return;
    };
    let arguments = expression_arguments(cx, tag_value.node);
    let mut positional = 0;
    let mut tag_arg = None;
    let mut content_arg = None;
    for (name, value) in &arguments {
        match name.as_deref() {
            Some("tag") => tag_arg = Some(*value),
            Some("content") => content_arg = Some(*value),
            Some(_) => {}
            None => {
                if positional == 0 {
                    tag_arg = Some(*value);
                } else if positional == 1 {
                    content_arg = Some(*value);
                }
                positional += 1;
            }
        }
    }
    let Some(tag_arg) = tag_arg else { return };
    let Some(tag_name) = crate::expr::literal_text(&cx.src, tag_arg) else {
        if declaration_checks {
            diags.error(
                Code::EnumTagNameNotStatic,
                cx.src.span(tag_arg),
                "the enum tag name must be a string literal",
            );
        }
        return;
    };
    let content = content_arg.and_then(|arg| crate::expr::literal_text(&cx.src, arg));
    if let Some(arg) = content_arg
        && content.is_none()
    {
        if declaration_checks {
            diags.error(
                Code::EnumTagNameNotStatic,
                cx.src.span(arg),
                "the adjacent content name must be a string literal",
            );
        }
        return;
    }
    if let Some(content_name) = content.as_deref() {
        if declaration_checks && content_name == tag_name {
            diags.error(
                Code::EnumTagNameConflict,
                cx.src.span(content_arg.unwrap_or(tag_arg)),
                "the adjacent tag and content names must be distinct",
            );
        }
        if declaration_checks || view.is_none() {
            return;
        }
    }

    let rename_type = cx.names.known.rename_type;
    let rename = cx.names.known.rename;
    let rename_all_type = cx.names.known.rename_all_type;
    let rename_all = cx.names.known.rename_all;
    let rename_case = cx.names.known.rename_case;
    let view_type_sources = view_facts
        .slots()
        .into_iter()
        .find_map(|(slot, sources)| (slot == Slot::Type).then_some(sources))
        .unwrap_or_default();
    let view_type_values = written_facts(cx, view_type_sources, item.def, traitless, view);
    let style_value = view_type_values
        .iter()
        .copied()
        .find(|value| concrete_fact(cx, *value, rename_all_type));
    let style = style_value
        .and_then(|value| rename_style_value(cx, value, rename_all_type, rename_all, rename_case));
    if let Some(value) = style_value
        && view.is_some_and(|head| value.owner == head.def)
        && style.is_none()
    {
        let site = rename_style_argument(cx, value, rename_all).unwrap_or(value.node);
        diags.error(
            Code::EnumTagNameNotStatic,
            cx.src.span(site),
            "a per-trait rename style on a tagged enum must name a `RenameCase` variant directly",
        );
        return;
    }
    let dynamic_style = style_value.is_some() && style.is_none();
    let variant_nodes: Vec<_> = hd_resolve::Src::child(decl, SyntaxKind::Block)
        .into_iter()
        .flat_map(NodeRef::children)
        .filter(|n| n.kind() == SyntaxKind::EnumVariant)
        .collect();
    for (variant_index, (variant, variant_node)) in variants.iter().zip(variant_nodes).enumerate() {
        let parameters: Vec<_> = hd_resolve::Src::child(variant_node, SyntaxKind::ParameterList)
            .into_iter()
            .flat_map(NodeRef::children)
            .filter(|n| n.kind() == SyntaxKind::Parameter)
            .collect();
        let positional = variant.fields.iter().all(|field| {
            cx.names
                .text(field.name)
                .starts_with(|c: char| c.is_ascii_digit())
        });
        if declaration_checks && positional && variant.fields.len() > 1 {
            let name = cx.names.text(variant.name);
            diags.error(
                Code::InvalidInternalTaggedVariant,
                cx.src.span(variant_node),
                &format!(
                    "`{name}` has multiple positional members; internal tagging cannot represent it"
                ),
            );
            continue;
        }
        if declaration_checks && positional && variant.fields.len() == 1 {
            let field = &variant.fields[0];
            if !internal_payload_allowed(cx, field.ty) {
                let site = parameters
                    .first()
                    .and_then(|p| p.children().find(|n| n.kind().is_type()))
                    .unwrap_or(variant_node);
                diags.error(
                    Code::InvalidInternalTaggedVariant,
                    cx.src.span(site),
                    &format!(
                        "`{}` wraps {}; an internally tagged newtype must wrap a struct or Map",
                        cx.names.text(variant.name),
                        hd_resolve::show_ty(&cx.names, field.ty)
                    ),
                );
            }
            continue;
        }
        for (member_index, (field, parameter)) in variant.fields.iter().zip(parameters).enumerate()
        {
            let source = hd_resolve::error_type::label(&cx.names, field);
            let member_sources = view_facts
                .slots()
                .into_iter()
                .find_map(|(slot, sources)| {
                    (slot == Slot::Member(variant_index, member_index)).then_some(sources)
                })
                .unwrap_or_default();
            let member_values = written_facts(cx, member_sources, item.def, traitless, view);
            let rename_value = member_values
                .iter()
                .copied()
                .find(|value| concrete_fact(cx, *value, rename_type));
            if view.is_some_and(|head| rename_value.is_some_and(|value| value.owner != head.def)) {
                continue;
            }
            let wire = match rename_value {
                Some(value) => {
                    let Some(name) = rename_name(cx, value, rename_type, rename, diags) else {
                        continue;
                    };
                    name
                }
                None if dynamic_style => continue,
                None => renamed(&source, style.as_deref()),
            };
            let conflicts = wire == tag_name || content.as_deref() == Some(wire.as_str());
            if conflicts {
                let view_site = view.and_then(|head| match rename_value {
                    Some(value) => (value.owner == head.def).then(|| cx.src.span(value.node)),
                    None => style_value
                        .filter(|value| value.owner == head.def)
                        .map(|value| cx.src.span(value.node)),
                });
                if view.is_some() && view_site.is_none() {
                    continue;
                }
                let site = view_site.unwrap_or_else(|| {
                    parameter
                        .name(&cx.src.parse.tokens)
                        .map_or_else(|| cx.src.span(parameter), |name| cx.src.token_span(name))
                });
                diags.error(
                    Code::EnumTagNameConflict,
                    site,
                    &format!("the member `{wire}` conflicts with the tagged enum field name"),
                );
            }
        }
    }
}

/// Checks the effective enum declaration metadata, and rejects direct
/// per-view tagging facts, once all exact local and module item heads are
/// available.
///
/// Cost: one pass over `heads` indexes each `by` impl of no trait,
/// `Serialize` or `Deserialize` under its self type's declaration; each
/// enum then reads its own entry. Linear in the heads, where a scan of
/// every head per enum was quadratic (#1910).
pub fn check_enum_tagging_decls(cx: &BodyCx<'_>, heads: &[Head<'_>], diags: &mut DiagBuf) {
    let serialize = cx.names.known.serialize;
    let deserialize = cx.names.known.deserialize;
    let tagging = cx.names.known.enum_tagging;
    // Per self type: the first no-trait `by` impl, and the `Serialize` and
    // `Deserialize` `by` impls in head order.
    let mut by_impls: HashMap<DefId, (Option<&Head<'_>>, Vec<&Head<'_>>)> = HashMap::default();
    crate::work::scan_work(heads.len());
    for candidate in heads {
        let Some(ItemData::Impl {
            trait_,
            by: Some(_),
            self_ty,
            ..
        }) = cx.lookup.item(candidate.def).map(|item| &item.data)
        else {
            continue;
        };
        let Some((def, _)) = cx.names.pool.adt(*self_ty) else {
            continue;
        };
        if *trait_ == DefId::NONE {
            by_impls.entry(def).or_default().0.get_or_insert(candidate);
        } else if *trait_ == serialize || *trait_ == deserialize {
            by_impls.entry(def).or_default().1.push(candidate);
        }
    }
    for head in heads.iter().filter(|head| head.kind == HeadKind::Enum) {
        let Some(item) = cx.lookup.item(head.def) else {
            continue;
        };
        let (traitless, views) = by_impls
            .get(&head.def)
            .map_or((None, &[][..]), |(t, v)| (*t, &v[..]));
        crate::work::scan_work(1 + views.len());
        let declaration = crate::structure::declaration_facts(
            cx,
            item,
            head.node,
            traitless.map(|head| head.node),
        );
        check_enum_tagging(
            cx,
            item,
            head.node,
            traitless,
            None,
            &declaration,
            &declaration,
            true,
            diags,
        );
        let declaration_sources = declaration
            .slots()
            .into_iter()
            .find_map(|(slot, sources)| (slot == Slot::Type).then_some(sources))
            .unwrap_or_default();
        let declaration_has_tagging =
            written_facts(cx, declaration_sources, head.def, traitless, None)
                .into_iter()
                .any(|value| concrete_fact(cx, value, tagging));

        for &view_head in views {
            let Some(block) = crate::structure::block_facts(cx, view_head.def, view_head.node)
            else {
                continue;
            };
            let block_sources = block
                .slots()
                .into_iter()
                .find_map(|(slot, sources)| (slot == Slot::Type).then_some(sources))
                .unwrap_or_default();
            let block_values =
                written_facts(cx, block_sources, head.def, traitless, Some(view_head));
            let mut direct_tagging = false;
            for value in block_values.iter().copied() {
                if !concrete_fact(cx, value, tagging) {
                    continue;
                }
                direct_tagging = true;
                diags.error(
                    Code::EnumTaggingNotOnDeclaration,
                    cx.src.span(value.node),
                    "enum tagging belongs on the enum declaration or its no-trait metadata block",
                );
            }
            let lines = crate::derive::member_lines(&cx.src, view_head.node);
            let replacement = lines
                .iter()
                .find(|line| line.name == "Self" && !line.extend);
            if declaration_has_tagging
                && !direct_tagging
                && let Some(line) = replacement
            {
                diags.error(
                    Code::EnumTaggingNotOnDeclaration,
                    line.list
                        .map_or_else(|| cx.src.span(view_head.node), |list| cx.src.span(list)),
                    "a per-trait replacement cannot remove the enum declaration's tagging fact",
                );
            }
            if !declaration_has_tagging || replacement.is_some() {
                continue;
            }
            let mut view = declaration.clone();
            crate::structure::edit_facts(cx, item, &mut view, &lines);
            check_enum_tagging(
                cx,
                item,
                head.node,
                traitless,
                Some(view_head),
                &declaration,
                &view,
                false,
                diags,
            );
        }
    }
}

/// Type-check consumed `annotate` expressions without attaching or executing
/// them (`annot.facts-of.result.compiler-decorators.v2`). Use the ordinary
/// expression checker in the fact type's generic environment, just as a
/// default expression does; metadata reading is not argument validation.
fn check_annotate(
    cx: &BodyCx<'_>,
    owner: DefId,
    node: NodeRef<'_>,
    diags: &mut DiagBuf,
) -> StageResult<()> {
    let mut expressions = node
        .children()
        .filter(|d| d.kind() == SyntaxKind::Decorator)
        .filter(|d| decorator_def(cx, *d) == Some(cx.names.known.annotate))
        .filter_map(|d| {
            Some((
                d.children().next()?,
                cx.lookup.item(cx.names.known.annotate)?,
            ))
        })
        .peekable();
    if expressions.peek().is_none() {
        return Ok(());
    }
    let def = cx.names.member(owner, PathKind::Hidden, "annotate check");
    let key = crate::ported::Key {
        def,
        part: crate::ported::Part::AnnotateCheck,
        node: node.index(),
    };
    if crate::ported::facts(cx, key, None, diags)?.is_some() {
        return Ok(());
    }
    let local = hd_types::LocalPool::new();
    let mut ck = new_ck(
        cx,
        &local,
        owner,
        def,
        BodyKind::Default,
        (Ty::VOID, RowId::EMPTY),
        diags,
    );
    let block = ck.b.open_block();
    for (e, item) in expressions {
        ck.move_to(cx.src.span(e).lo);
        let callee = match e.kind() {
            SyntaxKind::CallExpr => e.children().next(),
            _ => Some(e),
        };
        if let Some(callee) = callee.filter(|c| c.kind() == SyntaxKind::TypeArgsExpr)
            && let Some(path) = callee.children().next()
            && let Some(list) = hd_resolve::Src::child(callee, SyntaxKind::TypeArgumentList)
        {
            // `annot.typed-fact.pattern.scope`: this list declares a pattern
            // over the fact type's parameters, not a runtime instantiation
            // of annotate's T. Check its argument kinds and count normally,
            // then check the value arguments at annotate's default T. In
            // particular, a pattern may mention a parameter without `Copy`.
            let explicit = ck.callee_targs(path, list)?;
            if let Some(sig) = item.sig() {
                ck.fresh_generics(sig, &explicit, e)?;
            }
        }
        let args = ck.args_of(hd_resolve::Src::child(e, SyntaxKind::ArgumentList));
        ck.call_item(item, &[], &args, e, false, None)?;
    }
    let root = ck.b.close_block(block, None, Ty::VOID, node.index());
    ck.finish_body(root)?;
    Ok(())
}

/// Checks every fact and metadata expression written on the declaration
/// `node` of `owner` and on its members, at check time, though nothing
/// reads them (`annot.metadata.eval-as-fact`, `annot.fact.eval.unread`,
/// `cli.build.facts-at-run-time`): its decorators, the decorators of its
/// variants, members, parameters and methods, and the elements and list
/// expressions of the member lines of a derivation block. Nothing is
/// evaluated; each expression is type-checked as the code of `owner`'s
/// module, in the same bodies that a `Structure` builds its facts from, so
/// that the same errors are reported here once and dropped there. This
/// includes the block-on ban (`annot.fact.block-on.direct-call`) and a typed
/// fact against its member's type (`annot.typed-fact.check`). The
/// decorators of a module-level function are its facts body, which
/// [`check_facts`] checks.
pub fn check_decl_facts(cx: &BodyCx<'_>, owner: DefId, node: NodeRef<'_>, diags: &mut DiagBuf) {
    if let Err(e) = check_annotate(cx, owner, node, diags)
        && is_out_of_fuel(&e)
    {
        let _ = too_complex(cx, (owner, BodyKind::Fact), node, diags);
        return;
    }
    let data = cx.lookup.item(owner).map(|i| &i.data);
    let is_fn = matches!(data, Some(ItemData::Fn(_, _)));
    let lines = match (cx.lookup.item(owner), data) {
        (Some(item), Some(ItemData::Struct(_, _) | ItemData::Enum { .. })) => {
            crate::structure::declaration_facts(cx, item, node, None)
        }
        (_, Some(ItemData::Impl { by: Some(_), .. })) => {
            crate::structure::block_facts(cx, owner, node).unwrap_or_default()
        }
        _ => FactLines::default(),
    };
    // The decorators no slot holds: the declaration's own for a block,
    // trait, newtype or function (whose own are in its facts body), and
    // those of methods and parameters.
    let mut held = Vec::new();
    let slots = lines.slots();
    for &(_, sources) in &slots {
        for source in sources {
            if let FactSource::Value(e) = *source {
                held.push(e.index());
            }
        }
    }
    let mut places = Vec::new();
    crate::dupfacts::decorated(node, &mut places);
    let rest: Vec<FactSource<'_>> = places
        .into_iter()
        .filter(|p| !(is_fn && p.index() == node.index()))
        .flat_map(|p| fact_lines(cx, p))
        .filter(|e| !held.contains(&e.index()))
        .map(FactSource::Value)
        .collect();
    // Most declarations have no fact sources. Intern the hidden body
    // only for the first group that needs it, and share it across groups.
    let def = std::cell::LazyCell::new(|| cx.names.member(owner, PathKind::Hidden, "facts"));
    let groups = slots
        .iter()
        .map(|(slot, sources)| (lines.target(*slot), *sources))
        .chain(std::iter::once((FactTarget::Other, rest.as_slice())));
    for (target, sources) in groups {
        if sources.is_empty() {
            continue;
        }
        let def = *def;
        let first = sources.iter().find_map(|source| match *source {
            FactSource::Value(e) | FactSource::List(e) => Some(e.index()),
            FactSource::Body(..) => None,
        });
        if let Some(node) = first {
            let key = crate::ported::Key {
                def,
                part: crate::ported::Part::DeclarationFacts,
                node,
            };
            // Only its errors are wanted, and it has reported them.
            if let Ok(Some(_)) = crate::ported::facts(cx, key, None, diags) {
                continue;
            }
        }
        // A fact the checker cannot type yet leaves its list unchecked.
        // The declaration is one item: its first list that runs out of
        // fuel reports it, and the rest are not checked.
        if let Err(e) = fact_list_steps(cx, (owner, def), sources, (target, ""), node, diags)
            && is_out_of_fuel(&e)
        {
            let _ = too_complex(cx, (def, BodyKind::Fact), node, diags);
            break;
        }
    }
}

impl Ck<'_, '_> {
    /// A list of facts that is an expression, not a list literal, or a
    /// spread's operand in a literal (`annot.line.right-typed`,
    /// `annot.line.reference-elements`): `e` keeps its list element type,
    /// and each concrete value is referenced before it is stored in `Facts`. A value that is not a list is
    /// `not_list` (`annot.line.right.not-list`); one of a different element
    /// type is a type mismatch. `None` when it does not check.
    /// `Facts { items }` over `list`, which the new `Facts` and each copy
    /// of it share through one counted reference.
    fn facts_of_list(&mut self, list: Ref, (facts_ty, list_ty): (Ty, Ty), n: NodeRef<'_>) -> Ref {
        let (items, _) = self.new_object_ref(list, list_ty, false, n);
        let rec = self.b.refs_record(&[items]);
        self.b.emit(Tag::NewStruct, NONE, rec, facts_ty, n.index())
    }

    /// A list of the facts `facts` holds, which a spread consumes: a
    /// clone of the list its copies share. Cost: one copy of the list, in
    /// a facts body, which runs once.
    fn shared_facts_list(&mut self, facts: Ref, list_ty: Ty, n: NodeRef<'_>) -> StageResult<Ref> {
        use hd_tir::ir::{Callee, Place, PlaceRoot, Proj, ref_word};
        let pool = self.pool();
        let names = self.cx.names;
        let place = self.b.place(&Place {
            root: PlaceRoot::Value(facts),
            proj: vec![Proj::Field(0), Proj::Deref],
        });
        let shared = pool.reference(list_ty, false, false);
        let list = self
            .b
            .emit(Tag::Ref, place, ref_word::LOCAL, shared, n.index());
        let clone = names.known.clone;
        let ev = self.require_ref_noting(
            TraitRef {
                trait_: clone,
                self_ty: list_ty,
                args: TyList::EMPTY,
            },
            n,
            Code::UnsatisfiedTraitBound,
        )?;
        let callee = Callee::TraitMethod {
            trait_: clone,
            method: names.member(clone, PathKind::Member, "clone"),
            self_ty: list_ty,
            targs: TyList::EMPTY,
            choice: self.choice_of(ev.as_ref()),
        };
        Ok(self.emit_call(&callee, &[list], list_ty, false, false, n).0)
    }

    fn fact_list(
        &mut self,
        e: NodeRef<'_>,
        not_list: Code,
        items_ty: Ty,
    ) -> StageResult<Option<Ref>> {
        let pool = self.pool();
        let (r, t) = self.expr(e, Some(items_ty))?;
        let t = self.infer.resolve(pool, t);
        if self.list_item(t).is_none() {
            if !matches!(self.resolved(t), Ty::NEVER | Ty::POISON) {
                let msg = format!("expected a list of facts, found {}", self.show(t));
                self.err(not_list, e, &msg);
            }
            return Ok(None);
        }
        let mark = self.diags.mark();
        let r = self.coerce(
            r,
            t,
            items_ty,
            e,
            "member line list",
            ExpectPosition::General,
        );
        Ok((self.diags.errors_since(mark) == 0).then_some(r))
    }

    /// The declared result type of the function that the decorator line
    /// or member-line element `e` calls or names
    /// (`annot.decorator.bare-call-defaults`), or `None` when `e` names no
    /// function, as for a method chain.
    fn called_result(&self, e: NodeRef<'_>) -> Option<Ty> {
        let callee = match e.kind() {
            SyntaxKind::CallExpr => e.children().next(),
            _ => Some(e),
        };
        let callee = match callee {
            Some(c) if c.kind() == SyntaxKind::TypeArgsExpr => c.children().next(),
            c => c,
        }?;
        if !is_path(callee) {
            return None;
        }
        let def = self.resolve_path(&self.segments_expr(callee))?;
        match self.cx.lookup.item(def).map(|i| &i.data) {
            Some(ItemData::Fn(sig, _)) => Some(sig.ret),
            _ => None,
        }
    }

    /// Whether `def` is a typed fact type (`annot.typed-fact.declare`).
    fn is_typed_fact(&self, def: DefId) -> bool {
        self.cx
            .lookup
            .item(def)
            .is_some_and(|i| i.type_attrs().is_some_and(|a| a.fact_pattern.is_some()))
    }

    /// The typed fact type of the value `e` writes
    /// (`annot.typed-fact.declare`): the constructor of the called
    /// function's declared result type, or else of the type `e` checks at
    /// with no expected type, in a trial whose effects are undone. So a
    /// method chain, as in `length(3, 40).message("m")`, then checks at the
    /// fact type as its expected type, as a `let` binding would
    /// (`annot.typed-fact.check.inferred`).
    fn typed_fact_of(&mut self, e: NodeRef<'_>, single: bool) -> StageResult<Option<DefId>> {
        let pool = self.cx.names.pool;
        if let Some(TyData::Adt(AdtId::Declared(def), _)) =
            self.called_result(e).map(|t| pool.get(t))
        {
            return Ok(self.is_typed_fact(def).then_some(def));
        }
        self.trial(|ck| {
            let (_, t) = if single {
                ck.fact_value(e, None)?
            } else {
                ck.expr(e, None)?
            };
            let pool = ck.pool();
            Ok(Settle::Undo(match pool.get(ck.infer.resolve(pool, t)) {
                TyData::Adt(AdtId::Declared(def), _) if ck.is_typed_fact(def) => Some(def),
                _ => None,
            }))
        })
    }

    /// The type `target` stands for in the body of `owner`, or `None`
    /// where a typed fact is left out.
    fn fact_target(&mut self, target: FactTarget, owner: DefId) -> StageResult<Option<Ty>> {
        Ok(match target {
            FactTarget::Fn => Some(self.own_fn_ty(owner)?),
            FactTarget::Field(t) => Some(t),
            FactTarget::Other => None,
        })
    }

    /// Matches the pattern of the typed fact type `fact` against `target`
    /// (`annot.typed-fact.infer`): the arguments it infers, one per
    /// parameter of `fact` with a fresh variable for each the pattern does
    /// not mention, or `None` once a mismatch or a broken bound is
    /// reported at `at`.
    pub(crate) fn match_fact_pattern(
        &mut self,
        fact: DefId,
        target: Ty,
        at: NodeRef<'_>,
    ) -> StageResult<Option<Vec<Ty>>> {
        let pool = self.pool();
        let Some(item) = self.cx.lookup.item(fact) else {
            return Ok(None);
        };
        let Some(pattern) = item.type_attrs().and_then(|a| a.fact_pattern) else {
            return Ok(None);
        };
        let generics = item.generics.clone();
        let name = self.cx.names.text(item.name).to_owned();
        let vars: Vec<Ty> = generics
            .iter()
            .map(|_| self.infer.fresh(pool, VarKind::General))
            .collect();
        let want = pool.subst_owner(pattern, fact, &vars);
        // The target passes as an argument does (`annot.typed-fact.infer.call`).
        let target = self.norm_ty(target);
        if !self.unify_now(target, want) {
            let msg = format!(
                "the type {} does not fit the pattern of the typed fact type `{name}`",
                self.show(target)
            );
            self.err(Code::TypeMismatch, at, &msg);
            return Ok(None);
        }
        // A function target passes as a function value does, so its row
        // must fit the pattern's (`annot.typed-fact.infer.row`).
        let before = self.diags.len();
        if let (TyData::Fn { row: got, .. }, TyData::Fn { row: wanted, .. }) = (
            pool.get(self.infer.resolve(pool, self.resolved(target))),
            pool.get(self.infer.resolve(pool, want)),
        ) {
            self.fit_row(got, wanted, at, "a typed fact's target");
        }
        if self.diags.len() != before {
            return Ok(None);
        }
        // The bounds of the parameters the pattern mentions
        // (`annot.typed-fact.check.bounds`).
        let mentioned = std::cell::RefCell::new(Vec::new());
        pool.subst(pattern, &|p: ParamRef| {
            if p.owner == fact {
                mentioned.borrow_mut().push(p.index as usize);
            }
            None
        });
        let mentioned = mentioned.into_inner();
        for (i, g) in generics.iter().enumerate() {
            if !mentioned.contains(&i) {
                continue;
            }
            for b in &g.bounds {
                if let TyData::TraitValue { def, args, .. } =
                    pool.get(pool.subst_owner(*b, fact, &vars))
                {
                    let tref = TraitRef {
                        trait_: def,
                        self_ty: vars[i],
                        args,
                    };
                    self.require_ref(tref, at)?;
                }
            }
        }
        Ok((self.diags.len() == before).then_some(vars))
    }

    /// The settled type a fact expression has without a target-provided
    /// expected type. Context-only builders leave an inference variable and
    /// return `None`; a value such as `range(1, 10)` settles to `Range[i32]`.
    fn settled_fact_type(&mut self, e: NodeRef<'_>, single: bool) -> StageResult<Option<Ty>> {
        self.trial(|ck| {
            let diags = ck.diags.mark();
            let (_, ty) = if single {
                ck.fact_value(e, None)?
            } else {
                ck.expr(e, None)?
            };
            let ty = ck.zonk(ty);
            let pool = ck.pool();
            let settled =
                !pool.has_poison(ty) && !pool.has_infer(ty) && ck.diags.errors_since(diags) == 0;
            Ok(Settle::Undo(settled.then_some(ty)))
        })
    }

    /// Whether matching `fact` against `target` produces the concrete fact
    /// type `written`, without changing inference or reporting a diagnostic.
    fn fact_type_fits_target(
        &mut self,
        fact: DefId,
        target: Ty,
        written: Ty,
        at: NodeRef<'_>,
    ) -> StageResult<bool> {
        self.trial(|ck| {
            let Some(vars) = ck.match_fact_pattern(fact, target, at)? else {
                return Ok(Settle::Undo(false));
            };
            let inferred = ck
                .pool()
                .intern_ty(&TyData::Adt(AdtId::Declared(fact), ck.pool().list(&vars)));
            Ok(Settle::Undo(ck.unify_now(written, inferred)))
        })
    }

    /// A member of type `T?` offers the payload `T` when the fact expression
    /// already has the fact type that matching against `T` produces. A
    /// context-only builder has no settled type, so it keeps the ordinary
    /// whole-member match.
    fn match_fact_target(
        &mut self,
        fact: DefId,
        target: Ty,
        at: NodeRef<'_>,
        optional_written: Option<Ty>,
    ) -> StageResult<Option<Vec<Ty>>> {
        if let Some(written) = optional_written {
            let target = self.norm_ty(target);
            if let Some(payload) = self.option_arg(target)
                && self.fact_type_fits_target(fact, payload, written, at)?
            {
                return self.match_fact_pattern(fact, payload, at);
            }
        }
        self.match_fact_pattern(fact, target, at)
    }

    /// `h.fact::[D]()` on the handle type `handle`, `Field[S, F]`, whose
    /// written type argument is `m`: the pattern of the typed fact type
    /// `D` is matched against `F` as at attach time, and `m` is `D` at the
    /// arguments the match infers (`annot.handle.fact.pattern`). Arguments
    /// written on `D` must be those (`annot.handle.fact.pattern.written`).
    pub(crate) fn handle_fact_type(
        &mut self,
        handle: Ty,
        m: Ty,
        n: NodeRef<'_>,
    ) -> StageResult<()> {
        let pool = self.pool();
        let handle = self.infer.resolve(pool, self.resolved(handle));
        let TyData::Adt(_, args) = pool.get(handle) else {
            return Ok(());
        };
        let Some(&member) = pool.list_items(args).get(1) else {
            return Ok(());
        };
        let m = self.infer.resolve(pool, m);
        let Some((fact, _)) = pool.adt(m) else {
            return Ok(());
        };
        if self
            .cx
            .lookup
            .item(fact)
            .is_none_or(|i| i.type_attrs().is_none_or(|a| a.fact_pattern.is_none()))
        {
            return Ok(());
        }
        let Some(vars) = self.match_fact_target(fact, member, n, Some(m))? else {
            return Ok(());
        };
        let inferred = pool.intern_ty(&TyData::Adt(AdtId::Declared(fact), pool.list(&vars)));
        if !self.unify_now(m, inferred) {
            let msg = format!(
                "the handle's member type infers {}, but the call writes {}",
                self.show(inferred),
                self.show(m)
            );
            self.err(Code::TypeMismatch, n, &msg);
        }
        Ok(())
    }

    /// Unifies `a` with `b`, or leaves both as they were.
    pub(crate) fn unify_now(&mut self, a: Ty, b: Ty) -> bool {
        self.probe_keep(|ck| Settle::keep_if(ck.infer.unify(ck.pool(), a, b).is_ok()))
    }

    /// The value of the typed fact `e`, of the typed fact type `fact`, on a
    /// target of type `target`: it checks like `let f: D[A] = v`, where `A`
    /// is what the pattern infers from `target` (`annot.typed-fact.check`).
    /// `None` once an error is reported at `e`, so nothing follows from it.
    fn typed_fact(
        &mut self,
        fact: DefId,
        e: NodeRef<'_>,
        target: Ty,
        single: bool,
        optional_payload: bool,
    ) -> StageResult<Option<(Ref, Ty)>> {
        let pool = self.pool();
        let optional_written = if optional_payload {
            self.settled_fact_type(e, single)?
        } else {
            None
        };
        let Some(vars) = self.match_fact_target(fact, target, e, optional_written)? else {
            return Ok(None);
        };
        let want = pool.intern_ty(&TyData::Adt(AdtId::Declared(fact), pool.list(&vars)));
        let before = self.diags.len();
        let (r, t) = if single {
            self.fact_value(e, Some(want))?
        } else {
            self.expr(e, Some(want))?
        };
        if self.diags.len() != before {
            return Ok(None);
        }
        let r = self.coerce(r, t, want, e, "fact", ExpectPosition::General);
        Ok((self.diags.len() == before).then_some((r, want)))
    }

    /// The concrete type of the fact `e` written for `target`, or `None`
    /// once it does not check (the error is reported elsewhere) or its type
    /// is not settled. `single` marks a decorator's value.
    pub(crate) fn fact_type(
        &mut self,
        e: NodeRef<'_>,
        (target, owner): (FactTarget, DefId),
        single: bool,
    ) -> Option<Ty> {
        let before = self.diags.len();
        let ty = if let Some(fact) = self.typed_fact_of(e, single).ok().flatten() {
            let optional_payload = matches!(target, FactTarget::Field(_));
            let target = self.fact_target(target, owner).ok().flatten()?;
            self.typed_fact(fact, e, target, single, optional_payload)
                .ok()
                .flatten()?
                .1
        } else if single {
            self.fact_value(e, None).ok()?.1
        } else {
            self.expr(e, None).ok()?.1
        };
        if self.diags.len() != before {
            return None;
        }
        let ty = self.zonk(ty);
        let pool = self.pool();
        (!pool.has_poison(ty) && !pool.has_infer(ty)).then_some(ty)
    }

    /// The value one decorator line attaches, expected to be `want`.
    fn fact_value(&mut self, e: NodeRef<'_>, want: Option<Ty>) -> StageResult<(Ref, Ty)> {
        if e.kind() == SyntaxKind::NameExpr {
            let text = self.cx.src.text(self.cx.src.first(e)).to_owned();
            if let Some(Named::Item(def)) = self.scope_name(&text)
                && let Some(item) = self.cx.lookup.item(def)
                && matches!(&item.data, ItemData::Fn(_, _))
            {
                let args = Args {
                    positional: vec![],
                    spread: None,
                    after_spread: vec![],
                    named: vec![],
                    trailing: None,
                };
                return self.call_item(item, &[], &args, e, false, want);
            }
        }
        self.expr(e, want)
    }

    /// `facts_of(f)`: the call of `f`'s facts body, for a module-level
    /// function `f` named by the one argument (`annot.facts-of.target`).
    pub(crate) fn facts_of_call(
        &mut self,
        args: &Args<'_>,
        n: NodeRef<'_>,
    ) -> StageResult<(Ref, Ty)> {
        let pool = self.pool();
        let (facts_ty, items_ty) = facts_types(self.cx)?;
        let plain = args.spread.is_none()
            && args.after_spread.is_empty()
            && args.named.is_empty()
            && args.trailing.is_none();
        let (true, [arg]) = (plain, args.positional.as_slice()) else {
            self.err(Code::ArgumentCount, n, "`facts_of` takes one argument");
            return Ok((Ref(NONE), Ty::POISON));
        };
        // `Box::[i32]::get`: the owner's segments are those of the name
        // inside its type arguments, so the checks below see `Box`.
        let segs = match arg.children().next() {
            Some(base)
                if arg.kind() == SyntaxKind::PathExpr
                    && base.kind() == SyntaxKind::TypeArgsExpr =>
            {
                let [inner, _] = base.parts();
                let mut segs = self.segments_expr(inner);
                segs.push(self.cx.src.text(self.cx.src.last(*arg)).to_owned());
                segs
            }
            _ => self.segments_expr(*arg),
        };
        let Some(first) = segs.first() else {
            return Ok(self.bad_facts_target(*arg, "this argument is not a name"));
        };
        if self.find_local(self.cx.names.syms.intern(first)).is_some() {
            return Ok(self.bad_facts_target(*arg, "a local binding is not a declaration"));
        }
        if self.is_poison_name(first) {
            return Ok(self.poison_value(n));
        }
        let Some(def) = self.resolve_path(&segs) else {
            return self.unresolved_facts_target(*arg, &segs);
        };
        if !matches!(
            self.cx.lookup.item(def).map(|i| &i.data),
            Some(ItemData::Fn(_, _))
        ) {
            return Ok(self.bad_facts_target(*arg, "this name is not a function"));
        }
        // A function with no value-bearing decorator holds no facts.
        if !(self.cx.lookup.item(def))
            .and_then(Item::fn_attrs)
            .is_some_and(|a| a.has_facts)
        {
            let list = self.list_of(&[], items_ty, n)?;
            return Ok((self.facts_of_list(list, (facts_ty, items_ty), n), facts_ty));
        }
        let body = self.cx.names.member(def, PathKind::Hidden, "facts");
        let targs = pool.list(&[]);
        let a = self.b.refs_record(&[Ref(body.raw()), Ref(targs.0)]);
        let earlier = self.b.call_args_record(&[], hd_tir::ir::Providers::None);
        let call = self
            .b
            .emit(Tag::DefaultCall, a, earlier, facts_ty, n.index());
        Ok((call, facts_ty))
    }

    /// A `facts_of` argument that resolves to no declaration: an argument
    /// that names nothing reports the resolver's own error for its form,
    /// as the same name does anywhere else
    /// (`annot.facts-of.target.unresolved`), and one that names something
    /// other than a module-level function is `invalid-facts-of-target`
    /// (`annot.facts-of.target.error`). Each form uses
    /// the lookup an ordinary use of it uses, so the two cannot drift:
    /// a missing module member goes through `missing_export`
    /// (`unknown-import` or `private-import`), `Owner::name` through
    /// `path_owner` and the member lookup of a function reference
    /// (`unknown-method`), and a first name that names nothing is
    /// `unknown-name`. Cost: one lookup per path segment.
    fn unresolved_facts_target(
        &mut self,
        arg: NodeRef<'_>,
        segs: &[String],
    ) -> StageResult<(Ref, Ty)> {
        if arg.kind() == SyntaxKind::PathExpr {
            let name = &segs[segs.len() - 1];
            match self.path_owner(arg)? {
                Some(PathOwner::Poison) => return Ok(self.poison_value(arg)),
                Some(PathOwner::Missing) => return Ok((Ref(NONE), Ty::POISON)),
                Some(PathOwner::Module(m)) => {
                    // `resolve_path` found no export, so this reports.
                    self.missing_export(m, name, arg);
                    return Ok((Ref(NONE), Ty::POISON));
                }
                Some(PathOwner::Trait(tr, _)) => {
                    if self.trait_method(tr, name, arg).is_none() {
                        return Ok((Ref(NONE), Ty::POISON));
                    }
                    return Ok(
                        self.bad_facts_target(arg, "a trait method is not a module-level function")
                    );
                }
                Some(PathOwner::Type(t)) => {
                    if !self.has_member(t, name, arg)? {
                        return Ok((Ref(NONE), Ty::POISON));
                    }
                    return Ok(
                        self.bad_facts_target(arg, "a method is not a module-level function")
                    );
                }
                // The owner is a value: a bound method is no declaration.
                None => {}
            }
        }
        let first = &segs[0];
        let named = self.scope_name(first);
        // `expr.name.qualified.missing`: through a module, the first
        // segment its module does not declare.
        if let Some(Named::Module(m)) = named
            && self.export(m, &segs[1]).is_none()
        {
            self.missing_export(m, &segs[1], arg);
            return Ok((Ref(NONE), Ty::POISON));
        }
        if arg.kind() == SyntaxKind::FieldExpr {
            return self.field_facts_target(arg);
        }
        let sym = self.cx.names.syms.intern(first);
        let global = {
            let init = self.cx.init.borrow();
            init.globals.contains_key(&sym) || init.earlier.contains_key(&sym)
        };
        if named.is_none() && !global {
            let msg = format!("`{first}` is not defined");
            self.err(Code::UnknownName, arg, &msg);
            return Ok((Ref(NONE), Ty::POISON));
        }
        Ok(self.bad_facts_target(arg, "this name is not a function"))
    }

    /// A field access names no declaration: `User.missing`,
    /// `routes.home.x`, `config.path`. It is checked as the same
    /// expression is anywhere else, so a form that fails reports that
    /// check's own error (`type-used-as-value`, `unknown-field`), and one
    /// that checks names a value or a method, not a module-level
    /// function: `invalid-facts-of-target`
    /// (`annot.facts-of.target.unresolved`, `annot.facts-of.target.error`).
    /// The check runs in a trial that a clean argument rolls back, so the
    /// argument is not evaluated (`annot.facts-of.target`); a failed one
    /// keeps its poisoned nodes, as an erroneous body does. Cost: one
    /// check of the argument expression.
    fn field_facts_target(&mut self, arg: NodeRef<'_>) -> StageResult<(Ref, Ty)> {
        let failed = self.trial(|ck| {
            let mark = ck.diags.mark();
            ck.expr(arg, None)?;
            Ok(if ck.diags.errors_since(mark) > 0 {
                Settle::Keep(true)
            } else {
                Settle::Undo(false)
            })
        })?;
        if failed {
            return Ok((Ref(NONE), Ty::POISON));
        }
        Ok(self.bad_facts_target(arg, "a field access is not a function"))
    }

    /// `facts_of` used as a value, or on a target that is not a
    /// module-level function (`annot.facts-of.target.error`).
    pub(crate) fn bad_facts_target(&mut self, at: NodeRef<'_>, why: &str) -> (Ref, Ty) {
        let msg = format!("`facts_of` takes a module-level function: {why}");
        self.err(Code::InvalidFactsOfTarget, at, &msg);
        (Ref(NONE), Ty::POISON)
    }
}
