//! Derivation opt-ins grouped by the module that checks their template.
use crate::{BodyCx, structure::FactBodies};
use hd_base::{DefId, HashMap, HashSet, SliceSort as _, Span, Stage};
use hd_diag::{Code, DiagBuf};
use hd_resolve::{Item, ItemData};
use hd_tir::Body;
use hd_types::{AdtId, InternPool, TyData};

/// What a module's derivations add to its `check` entry: the derived
/// implementations' methods and their bodies (`crates/hd_mono/DESIGN.md` §12.3).
#[derive(Default)]
pub struct Derived {
    pub items: Vec<Item>,
    pub bodies: Vec<Body>,
    /// First successful opt-in order, independent of task scheduling.
    structures: Vec<(DefId, hd_structure::Target)>,
    owners: HashSet<DefId>,
    requested: HashSet<(DefId, DefId)>,
}

/// One derivation opt-in of a module: its item's index, the opt-in, and
/// the facts bodies of the `Structure` it sees, or `None` when they are
/// not generated (its `Structure` then gets no bodies).
pub type OptInEntry = (usize, crate::derive::OptIn, Option<FactBodies>);

/// A failing member of a derivation opt-in.
pub struct OptInFinding {
    /// The opt-in's index among its module's own items.
    item: usize,
    /// The struct or enum the member belongs to, and the member's
    /// written type position in it.
    data: DefId,
    slot: u32,
    /// Whether the opt-in derives `Eq`, `PartialOrd`, `Ord` or `Hash`, whose
    /// failing member is `derive-field-missing-trait`.
    compare: bool,
    /// A member that a skip fact omits but that declares no default for
    /// `build` (`annot.impl-fact.skips.no-default`).
    no_default: bool,
    message: String,
}

type Decl = HashMap<DefId, Option<FactBodies>>;
/// Resolve derivations in caller scope before switching to template scope.
pub fn opt_ins<'t>(
    cx: &BodyCx<'t>,
    heads: &[hd_resolve::Head<'t>],
    repl: bool,
    module: impl Fn(DefId) -> Option<hd_base::ModuleId>,
    mut foreign: impl FnMut(
        &crate::derive::OptIn,
        &[crate::derive::MemberLine<'t>],
        (&mut Decl, &mut Derived),
    ) -> Option<FactBodies>,
    diags: &mut DiagBuf,
) -> (Derived, std::collections::BTreeMap<usize, Vec<OptInEntry>>) {
    let names = cx.names;
    // Per template module, in module order: the opt-ins it checks.
    let mut groups: std::collections::BTreeMap<usize, Vec<OptInEntry>> =
        std::collections::BTreeMap::new();
    // Per struct or enum, its declaration facts bodies, built once.
    let mut decl: HashMap<DefId, Option<FactBodies>> = HashMap::default();
    let mut decl_types: HashMap<DefId, Option<crate::SlotTypes>> = HashMap::default();
    let mut derived = Derived::default();
    let hx = HeadIndex::new(heads);
    for (i, it) in cx.lookup.own.iter().enumerate() {
        let ItemData::Impl { trait_, kind, .. } = &it.data else {
            continue;
        };
        if !matches!(
            kind,
            hd_resolve::ImplKind::Derived | hd_resolve::ImplKind::Derivation
        ) || *trait_ == DefId::NONE
        {
            continue;
        }
        // A rejected block (`misplaced-derivation`) derives nothing.
        if hd_resolve::lower::misplaced_block(&names, cx.session, cx.lookup, it).is_some() {
            continue;
        }
        let template = hd_resolve::lower::template_of(cx.lookup, *trait_);
        // A derivation block needs a template, and a comparison trait or
        // `Hash` is derived only with `@derive` (`annot.block.template`,
        // `trait.derive.cmp-every-member`). An unimported `Structure` is
        // already `unknown-trait`.
        let comparison = [
            names.known.eq,
            names.known.partial_ord,
            names.known.ord,
            names.known.hash,
        ]
        .contains(trait_);
        if *kind == hd_resolve::ImplKind::Derivation && (template.is_none() || comparison) {
            if hd_resolve::lower::names_std_structure(&names, cx.scope)
                && let Some(h) = hx.first(it.def)
            {
                let name = names.display_name(*trait_);
                let why = if comparison {
                    "is derived only with `@derive`"
                } else {
                    "has no template"
                };
                diags.error(
                    Code::UnderivableTrait,
                    cx.src.span(h.node),
                    &format!("`{name}` {why}, so a derivation block cannot derive it"),
                );
            }
            continue;
        }
        let Some(template) = template else {
            // `@derive` of a trait with no template derives nothing
            // (`annot.derive.other`, `annot.derive.error-trait`).
            // A newtype derives through its base type instead, with
            // no template (`trait.derive.newtype.*`).
            if *kind == hd_resolve::ImplKind::Derived
                && let ItemData::Impl { self_ty, .. } = &it.data
                && let Some((def, _)) = names.pool.adt(*self_ty)
                && !cx
                    .lookup
                    .own_index
                    .get(&def)
                    .is_some_and(|&i| matches!(cx.lookup.own[i].data, ItemData::Newtype(..)))
                && let Some(span) =
                    hd_resolve::lower::derive_span(&names, cx.scope, &cx.src, hx.of(def), *trait_)
            {
                let name = names.display_name(*trait_);
                diags.error(
                    Code::UnderivableTrait,
                    span,
                    &format!("`{name}` has no template and cannot be derived"),
                );
            }
            continue;
        };
        let Some(tm) = module(template) else {
            continue;
        };
        let block = hx.first(it.def).map(|h| h.node);
        let omitted = block.map_or_default(|b| crate::derive::omitted_members(&cx.src, b));
        if let Some(b) = block {
            crate::derive::check_omitted_defaults(&names, cx.lookup, &cx.src, (it, b), diags);
        }
        if let Some(mut opt) = crate::derive::OptIn::new(&names, cx.lookup, it, template, &omitted)
        {
            let lines = block.map_or_default(|b| crate::derive::member_lines(&cx.src, b));
            // REPL inputs keep the facts visible when their derivation
            // was built. A later input's traitless block must not reuse
            // an earlier derivation's declaration Structure owner.
            opt.lines = !lines.is_empty() || repl;
            if hx.first(opt.data).is_some()
                && let Some(types) = derivation_fact_types(cx, &hx, (&opt, &lines), &mut decl_types)
            {
                opt.set_fact_types(&types);
                if (*trait_ == names.known.serialize || *trait_ == names.known.deserialize)
                    && let Some(head) = hx.first(opt.data)
                {
                    crate::facts::check_wire_names(cx, &opt, head.node, &types, diags);
                }
            }
            let facts = if hx.first(opt.data).is_some() {
                derivation_facts(cx, &hx, (&opt, &lines), &mut decl, &mut derived)
            } else {
                foreign(&opt, &lines, (&mut decl, &mut derived))
            };
            groups.entry(tm.idx()).or_default().push((i, opt, facts));
        }
    }
    (derived, groups)
}

pub fn finish(
    cx: &BodyCx<'_>,
    mut derived: Derived,
    mut found: Vec<OptInFinding>,
    item_span: impl Fn(DefId, u32) -> Span,
    diags: &mut DiagBuf,
) -> Derived {
    // As in rustc's lazy mono collection, start at actual calls. The
    // owner is shared across template modules unless its facts differ.
    // cost: One probe per rewritten call and per protocol method per owner,
    // then only the requested bodies and their transitive helpers.
    let gcx = hd_structure::Cx {
        names: &cx.names,
        items: cx.lookup,
        stage: Stage::Body,
    };
    for (owner, target) in derived.structures.drain(..) {
        if let Ok(g) = hd_structure::derivation(&gcx, &target, owner, &derived.requested) {
            derived.items.extend(g.items);
            derived.bodies.extend(g.bodies);
        }
    }
    // A derived newtype's base type must implement the trait.
    let hcx = crate::header::HeaderCx {
        names: cx.names,
        lookup: cx.lookup,
        impls: cx.impls,
        global: cx.global,
        solver: cx.solver,
        session: cx.session,
        fuel: cx.fuel,
    };
    if let Ok(fs) = crate::header::derived_newtypes(&hcx, cx.lookup.own) {
        for f in fs {
            diags.error(f.code, item_span(f.item, f.slot), &f.message);
        }
    }
    found.sort_stable_by_key(|f| (f.item, f.slot));
    // A field that misses several derived comparison traits is one
    // error at the field, for the first trait (spec 09
    // `trait.derive.field-missing-trait`).
    let mut seen = HashSet::default();
    for f in found {
        if f.compare {
            if !seen.insert((f.data, f.slot)) {
                continue;
            }
            let def = cx.lookup.own[f.item].def;
            diags.error(
                Code::DeriveFieldMissingTrait,
                item_span(def, f.slot),
                &f.message,
            );
        } else {
            let def = cx.lookup.own[f.item].def;
            let code = if f.no_default {
                Code::OmittedMemberWithoutDefault
            } else {
                Code::MemberNotDerivable
            };
            diags.error(code, item_span(def, 0), &f.message);
        }
    }
    derived
}

/// Checks opt-ins whose template module `tcx` sees: each checks the
/// template methods its block does not write (`annot.block.methods`).
/// A clean opt-in adds its derive instances and, once per owner, the
/// bodies of the `Structure` it sees to `derived` (`crates/hd_mono/DESIGN.md` §12.3);
/// a `Structure` the generator does not carry yet adds no body, so a
/// call of it stops at collection.
pub fn check_opt_ins(
    tcx: &BodyCx<'_>,
    theads: &[hd_resolve::Head<'_>],
    opts: &[OptInEntry],
    derived: &mut Derived,
) -> Vec<OptInFinding> {
    let names = tcx.names;
    let k = names.known;
    let bodies: HashMap<_, _> = hd_resolve::body_nodes(&names, &tcx.src, theads)
        .into_iter()
        .collect();
    let mut out = Vec::new();
    for (i, opt, facts) in opts {
        let methods_of = |d: DefId| match tcx.lookup.item(d).map(|it| &it.data) {
            Some(ItemData::Impl { methods, .. }) => methods.clone(),
            _ => Vec::new(),
        };
        let written: HashSet<_> = methods_of(opt.impl_).into_iter().map(|w| w.0).collect();
        let methods: Vec<_> = methods_of(opt.template)
            .into_iter()
            .filter(|(n, _)| !written.contains(n))
            .filter_map(|(_, d)| bodies.get(&d).map(|&node| (d, node)))
            .filter(|(_, n)| hd_resolve::Src::child(*n, hd_syntax::SyntaxKind::Block).is_some())
            .collect();
        // A template the checker cannot carry yet decides nothing.
        if let Ok(checked) = crate::derive::check_opt_in(tcx, opt, &methods) {
            let compare = [k.eq, k.partial_ord, k.ord, k.hash].contains(&opt.trait_);
            if checked.failures.is_empty() && checked.bodies.len() == methods.len() {
                for template in checked.bodies {
                    if let Ok((it, b)) =
                        crate::derive::instance(tcx, opt, template, &mut derived.requested)
                    {
                        derived.items.push(it);
                        derived.bodies.push(b);
                    }
                }
                // The `Structure` this derivation sees, generated once
                // per owner (`annot.structure.per-derivation`).
                let owner = opt.structure_owner();
                if let Some(facts) = facts
                    && !derived.owners.contains(&owner)
                    && let Ok(target) = crate::structure::structure_target(tcx, opt, facts)
                {
                    derived.owners.insert(owner);
                    derived.structures.push((owner, target));
                }
            }
            out.extend(
                checked
                    .failures
                    .into_iter()
                    .map(|(member, message)| (member, message, false))
                    .chain(checked.no_default.into_iter().map(|(m, s)| (m, s, true)))
                    .map(|(member, message, no_default)| OptInFinding {
                        item: *i,
                        data: opt.data,
                        slot: opt.members[member].slot,
                        compare: compare && !no_default,
                        no_default,
                        message,
                    }),
            );
        }
    }
    out
}

/// The facts bodies of the `Structure` that `opt` sees (annotations,
/// "Facts"), checked in the target's module `cx`: the declaration facts
/// of its struct or enum, built once per type into `decl` by
/// [`declaration_bodies`]; and when the derivation's member `lines` edit
/// them, the edited slots' own bodies. New bodies join `derived`. `None`
/// when a fact is not generated yet.
fn derivation_facts<'t>(
    cx: &BodyCx<'t>,
    heads: &HeadIndex<'_, 't>,
    (opt, lines): (&crate::derive::OptIn, &[crate::derive::MemberLine<'t>]),
    decl: &mut HashMap<DefId, Option<FactBodies>>,
    derived: &mut Derived,
) -> Option<FactBodies> {
    let pool = cx.names.pool;
    let data = opt.data;
    let base = decl
        .entry(data)
        .or_insert_with(|| declaration_bodies(cx, heads, data, derived))
        .clone()?;
    if !opt.lines {
        return Some(base);
    }
    let item = cx.lookup.item(data)?;
    let node = heads.first(data)?.node;
    let mut view = crate::structure::declaration_facts(cx, item, node, traitless(cx, heads, data));
    let edited = crate::structure::edit_facts(cx, item, &mut view, lines);
    // The derivation's bodies are in its own scope, where the target is
    // the struct or enum at the derivation's arguments.
    if let TyData::Adt(_, args) = pool.get(opt.target) {
        view.retarget(cx, data, pool.list_items(args));
    }
    let (own, bodies) =
        crate::structure::fact_bodies(cx, (opt.impl_, ""), (&view, node), Some((&edited, &base)))?;
    derived.bodies.extend(bodies);
    Some(own)
}

/// The known fact types of each slot that the derivation `opt` sees
/// (`annot.impl-fact.skips.known`): its target's declaration facts, edited
/// by its member `lines`, typed in module `cx`, which declares the target.
/// A derivation without lines sees the declaration's, typed once per type
/// into `cache`.
fn derivation_fact_types<'t>(
    cx: &BodyCx<'t>,
    heads: &HeadIndex<'_, 't>,
    (opt, lines): (&crate::derive::OptIn, &[crate::derive::MemberLine<'t>]),
    cache: &mut HashMap<DefId, Option<crate::SlotTypes>>,
) -> Option<crate::SlotTypes> {
    let data = opt.data;
    let typed = || {
        let item = cx.lookup.item(data)?;
        let node = heads.first(data)?.node;
        let mut view =
            crate::structure::declaration_facts(cx, item, node, traitless(cx, heads, data));
        crate::structure::edit_facts(cx, item, &mut view, lines);
        Some(crate::declaration_types(cx, data, &view))
    };
    if lines.is_empty() {
        cache.entry(data).or_insert_with(typed).clone()
    } else {
        typed()
    }
}

/// The node of the derivation block with no trait for `data` among the
/// items of module `cx`, if it has one.
pub fn traitless<'t>(
    cx: &BodyCx<'t>,
    heads: &HeadIndex<'_, 't>,
    data: DefId,
) -> Option<hd_syntax::NodeRef<'t>> {
    let block = *heads
        .traitless
        .get_or_init(|| {
            let mut by_data: HashMap<DefId, DefId> = HashMap::default();
            hd_resolve::work::derive_work(cx.lookup.own.len());
            for it in cx.lookup.own {
                if let Some(def) = traitless_target(cx.names.pool, it) {
                    by_data.entry(def).or_insert(it.def);
                }
            }
            by_data
        })
        .get(&data)?;
    heads.first(block).map(|h| h.node)
}

/// A module's heads by item, and its derivation blocks with no trait by
/// target, indexed once for the module's derivations (#1928): a
/// derivation asks each by one probe, not a scan of the heads or items.
pub struct HeadIndex<'h, 't> {
    heads: &'h [hd_resolve::Head<'t>],
    /// Each item's heads, in order.
    by_def: HashMap<DefId, Vec<usize>>,
    /// The first block with no trait of each target among the items
    /// ([`traitless`]), made on the first derivation that asks.
    traitless: std::cell::OnceCell<HashMap<DefId, DefId>>,
}

impl<'h, 't> HeadIndex<'h, 't> {
    #[must_use]
    pub fn new(heads: &'h [hd_resolve::Head<'t>]) -> Self {
        hd_resolve::work::derive_work(heads.len());
        let mut by_def: HashMap<DefId, Vec<usize>> = HashMap::default();
        for (i, h) in heads.iter().enumerate() {
            by_def.entry(h.def).or_default().push(i);
        }
        HeadIndex {
            heads,
            by_def,
            traitless: std::cell::OnceCell::new(),
        }
    }

    /// The heads of `def`, in order.
    fn of(&self, def: DefId) -> impl Iterator<Item = &'h hd_resolve::Head<'t>> + '_ {
        hd_resolve::work::derive_work(1);
        let heads = self.heads;
        self.by_def
            .get(&def)
            .into_iter()
            .flatten()
            .map(move |&i| &heads[i])
    }

    /// The first head of `def`.
    pub fn first(&self, def: DefId) -> Option<&'h hd_resolve::Head<'t>> {
        hd_resolve::work::derive_work(1);
        let &i = self.by_def.get(&def)?.first()?;
        self.heads.get(i)
    }
}

/// Whether `it` is a derivation block with no trait for `data`.
pub fn traitless_for(pool: &InternPool, it: &Item, data: DefId) -> bool {
    traitless_target(pool, it) == Some(data)
}

/// The struct or enum that `it` targets, when it is a derivation block
/// with no trait.
fn traitless_target(pool: &InternPool, it: &Item) -> Option<DefId> {
    match &it.data {
        ItemData::Impl {
            trait_,
            by: Some(_),
            self_ty,
            ..
        } if *trait_ == DefId::NONE => match pool.get(*self_ty) {
            TyData::Adt(AdtId::Declared(def), _) => Some(def),
            _ => None,
        },
        _ => None,
    }
}

/// The declaration facts bodies of the struct or enum `data`, which
/// module `cx` declares (`annot.fact.shared`): its decorators, edited by
/// its block with no trait when `cx` holds that block. New bodies join
/// `derived`. `None` when a fact is not generated yet.
pub fn declaration_bodies<'t>(
    cx: &BodyCx<'t>,
    heads: &HeadIndex<'_, 't>,
    data: DefId,
    derived: &mut Derived,
) -> Option<FactBodies> {
    let item = cx.lookup.item(data)?;
    let node = heads.first(data)?.node;
    let facts = crate::structure::declaration_facts(cx, item, node, traitless(cx, heads, data));
    let (b, bodies) = crate::structure::fact_bodies(cx, (data, ""), (&facts, node), None)?;
    derived.bodies.extend(bodies);
    Some(b)
}
