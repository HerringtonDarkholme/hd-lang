//! Stage B of header validation (`crates/hd_iface/DESIGN.md` §4.10.1;
//! `crates/hd_check/DESIGN.md` (trait solver) §1.1, §3.7, §5.1), the `HeaderCheck(F)` task's work:
//! the header checks that need goals. Written header types against their
//! declared bounds, each impl's supertraits, and delegation targets are
//! `Implements` goals asked through the solver, under the item's
//! environment (built as a body builds its own), with the unit's view
//! of the impls: its closure's tables and impl universe (§3.2). Each
//! item's goals share one fuel budget and one item memo.
//!
//! Compiler-supplied traits are not the solver's yet (§3.9), so a goal on
//! one of them reports nothing here. A goal whose proof needs more than 64
//! nested bounds (`Overflow`) is `trait-resolution-depth`, as in a body
//! (`trait.bound.depth.limit`). An item whose goals run out of fuel is one
//! `item-too-complex` on the item (`fn.limit.complexity.error`), and its
//! remaining goals are not asked. Otherwise only `Fails` is an error.

use hd_base::{DefId, Fuel, InferVar, StageResult, Symbol};
use hd_diag::Code;
use hd_iface::{FnSig, Generic, ImplKind, Item, ItemData, Lookup, Names};
use hd_types::AdtId;
use hd_types::solver::{
    Answer, BodyMemo, EnvKey, GlobalMemo, Goal, ImplView, Impls, ParamEnv, SolveCx, Solver,
    TraitRef,
};
use hd_types::{ParamRef, RowId, Ty, TyData, TyList, Types};

use crate::body::{TOO_COMPLEX, add_bound};
use crate::dep_results::{Written, goal_tuple, written_escapes};
use crate::results::Inferred;

/// `types.limit.type-size.error` on a written type.
const TYPE_TOO_LARGE: &str =
    "this type nests deeper than the compiler allows; name a struct to wrap part of it";

/// What a unit's header check sees: the items of its closure, its view
/// of the impls, the run memo and the solver.
pub struct HeaderCx<'a> {
    pub names: Names<'a>,
    pub lookup: &'a Lookup<'a>,
    pub impls: &'a ImplView<'a>,
    pub global: &'a GlobalMemo,
    pub solver: &'a dyn Solver,
    /// For a REPL input: the modules of its session, which count as one
    /// module for derivation templates ([`crate::BodyCx::session`]). Empty
    /// otherwise.
    pub session: &'a [hd_base::PathId],
    /// The fuel of each item's goals: `Fuel::BODY_DEFAULT`, or the smaller
    /// budget a test sets for bodies ([`crate::BodyCx::fuel`]).
    pub fuel: u64,
}

impl HeaderCx<'_> {
    /// The declarations the solver's compiler-supplied rows read, with the
    /// value rule's decisions under this lookup alone kept in `local`
    /// ([`crate::value::SolverDecls`]).
    fn decls<'m>(
        &self,
        local: &'m mut crate::value::InlineDecls,
    ) -> crate::value::SolverDecls<'_, 'm> {
        crate::value::SolverDecls::new(self.lookup, self.names, self.global, local)
    }
}

/// One problem stage B found: the item, a code and a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub item: DefId,
    /// Which written position of the item (`anchor` slots): 0 is its header.
    pub slot: u32,
    pub code: Code,
    pub message: String,
    /// The slots of the item's type positions a fix-it writes `*` before:
    /// `recursive-value-type` on each field or newtype base that holds its
    /// own type (`data.struct.no-recursion.fix`,
    /// `data.enum.no-recursion.fix`, `types.newtype.no-recursion.fix`).
    /// Empty for every other finding.
    pub ref_fix: Vec<u32>,
    /// Visibility choices, ranked: declaration and whether to expose it.
    /// `DefId`s are remapped through the unit's existing own-item index.
    pub visibility_fix: Vec<(DefId, bool)>,
}

impl Finding {
    /// A finding with no fix-it.
    pub(crate) fn new(item: DefId, slot: u32, code: Code, message: String) -> Self {
        Self {
            item,
            slot,
            code,
            message,
            ref_fix: Vec::new(),
            visibility_fix: Vec::new(),
        }
    }
}

/// Stage B over a unit's interface items that `HeaderCheck(F)` covers
/// ([`InterfaceCheck::checks`]), in item order: bounds of written header types
/// (`trait.bound.no-implied`), the supertraits of each impl
/// (`trait.super.impl-bounds`), and delegation targets.
pub fn stage_b(cx: &HeaderCx<'_>, items: &hd_iface::Items) -> StageResult<Vec<Finding>> {
    let mut held = InterfaceCheck::new(&cx.names, cx.lookup);
    stage_b_over(cx, items.iter().filter(|it| held.checks(it)))
}

/// Whether an interface item is part of its unit's API, not a private
/// type declaration carried for the solver's walks.
fn api_item(it: &Item) -> bool {
    it.public
        || !matches!(
            it.data,
            ItemData::Struct(..)
                | ItemData::Enum { .. }
                | ItemData::Newtype(..)
                | ItemData::Alias { .. }
        )
}

/// Stage B over the items of one module that `HeaderCheck` leaves out
/// ([`InterfaceCheck::checks`]): its private items, and its impls that name
/// one. `cx`'s lookup holds the module's own items, private ones included:
/// a body check's view, not an interface's.
pub fn private_items(cx: &HeaderCx<'_>, items: &[Item]) -> StageResult<Vec<Finding>> {
    let mut held = InterfaceCheck::new(&cx.names, cx.lookup);
    stage_b_over(cx, items.iter().filter(|it| !held.checks(it)))
}

/// Which items `HeaderCheck(F)` checks: an item that the interfaces of
/// `lookup` hold, whose header names only items they hold. Any other item,
/// a private one or an impl that names one, is checked with its module's
/// bodies ([`private_items`]), where its private names are seen.
///
/// Whether a type names only held items is kept per type across the
/// items asked, so a header costs its own types, not the types an alias
/// it names expands to again (#1825): a chain of n public aliases costs
/// n types, not n² / 2.
pub struct InterfaceCheck<'n, 'a> {
    pool: &'n hd_types::InternPool,
    lookup: &'n Lookup<'a>,
    held: hd_base::HashMap<Ty, bool>,
}

impl<'n, 'a> InterfaceCheck<'n, 'a> {
    #[must_use]
    pub fn new(names: &'n Names<'_>, lookup: &'n Lookup<'a>) -> Self {
        InterfaceCheck {
            pool: names.pool,
            lookup,
            held: hd_base::HashMap::default(),
        }
    }

    /// Whether an interface holds `d` as part of the API: a private type
    /// declaration it carries only for a dependent's `Copy` and marker
    /// walks (`interface_items` in `selfhost/src/resolve/iface.hd`) is checked with its module.
    fn holds(&self, d: DefId) -> bool {
        d == DefId::NONE || self.lookup.interface_satisfies(d, api_item)
    }

    /// Whether `HeaderCheck(F)` checks `it`.
    pub fn checks(&mut self, it: &Item) -> bool {
        if !api_item(it) || !self.holds(it.def) {
            return false;
        }
        let (mut defs, mut tys) = (Vec::new(), Vec::new());
        hd_iface::header_parts(self.pool, it, &mut defs, &mut tys);
        defs.iter().all(|&d| self.holds(d)) && tys.into_iter().all(|t| self.ty_held(t))
    }

    /// Whether every item `t` names, through its parts, is held: a walk
    /// of the types not asked before with its own stack, each type's
    /// answer after its parts'.
    fn ty_held(&mut self, t: Ty) -> bool {
        let mut stack = vec![(t, false)];
        let (mut defs, mut parts) = (Vec::new(), Vec::new());
        while let Some((u, ready)) = stack.pop() {
            if !ready && self.held.contains_key(&u) {
                continue;
            }
            hd_iface::ty_parts(self.pool, u, &mut defs, &mut parts);
            if ready {
                let ok = defs.iter().all(|&d| self.holds(d))
                    && parts
                        .iter()
                        .all(|p| self.held.get(p).copied().unwrap_or(true));
                self.held.insert(u, ok);
            } else {
                crate::work::header_type();
                stack.push((u, true));
                stack.extend(parts.iter().map(|&p| (p, false)));
            }
            defs.clear();
            parts.clear();
        }
        self.held.get(&t).copied().unwrap_or(true)
    }
}

fn stage_b_over<'i>(
    cx: &HeaderCx<'_>,
    items: impl Iterator<Item = &'i Item>,
) -> StageResult<Vec<Finding>> {
    let mut out = Vec::new();
    let mut cycles = crate::value::ProjectionCycles::default();
    let mut clean = hd_base::HashSet::default();
    let mut values = crate::value::InlinePass::default();
    let mut private = hd_base::HashMap::default();
    let mut slots = crate::dep_results::SlotCounts::new(cx.names.known.suspend);
    for it in items {
        let mut hc = ItemCheck::new(cx, it, &mut out);
        hc.cycles = cycles;
        hc.clean = clean;
        hc.values = values;
        hc.private = private;
        hc.slots = slots;
        hc.item(it)?;
        cycles = hc.cycles;
        clean = hc.clean;
        values = hc.values;
        private = hc.private;
        slots = hc.slots;
    }
    Ok(out)
}

/// The supertrait check of a local trait impl, with `cx`'s view of the
/// impls as it is where the impl is declared: a supertrait impl declared
/// later is not known yet (`names.member.known-impl`,
/// `trait.impl.local.lookup`).
pub fn local_supertraits(cx: &HeaderCx<'_>, it: &Item) -> StageResult<Vec<Finding>> {
    let mut out = Vec::new();
    if !matches!(&it.data, ItemData::Impl { trait_, kind, .. }
        if *trait_ != DefId::NONE
            && kind.is_impl()
            && !matches!(kind, ImplKind::TupleTemplate | ImplKind::UnionTemplate))
    {
        return Ok(out);
    }
    let mut hc = ItemCheck::new(cx, it, &mut out);
    hc.supertraits(it)?;
    Ok(out)
}

/// The derived implementations of `items` whose type is a newtype: the base
/// type must implement the derived trait
/// (`trait.derive.newtype.requires`); one that does not is an error at the
/// base type, slot 1 of the derived implementation
/// (`trait.derive.newtype.requires.error`). `items` are a module's own
/// items, private ones included: a body check's view, not an interface's.
pub fn derived_newtypes(cx: &HeaderCx<'_>, items: &[Item]) -> StageResult<Vec<Finding>> {
    let mut out = Vec::new();
    for it in items {
        let ItemData::Impl {
            trait_,
            trait_args,
            self_ty,
            kind: ImplKind::Derived,
            ..
        } = &it.data
        else {
            continue;
        };
        let mut hc = ItemCheck::new(cx, it, &mut out);
        let tv = hc.pool().intern_ty(&TyData::TraitValue {
            def: *trait_,
            args: *trait_args,
            bindings: vec![],
        });
        hc.derived_newtype(*self_ty, tv)?;
    }
    Ok(out)
}

/// Where an entry-point finding sits in the declaration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryAt {
    /// The function's name.
    Name,
    /// The written result type.
    Result,
    /// A requirement key, by its trait.
    Key(DefId),
}

/// One problem with an entry point (`module.entry.*`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryFinding {
    pub at: EntryAt,
    pub code: Code,
    pub message: String,
}

/// The rules of a public `main` or `main!` in an entry module
/// (`module.entry.parameters`, `.result-termination`, `.row.host`). A
/// function with parameters or generic parameters is one error and nothing
/// more: its result and row are not checked. Otherwise each requirement
/// key must be one of the `host` capability traits of the runtime profile,
/// and the result must implement `std.process.Termination`, asked of the
/// solver as an ordinary trait bound.
pub fn entry_point(cx: &HeaderCx<'_>, it: &Item, host: &[DefId]) -> StageResult<Vec<EntryFinding>> {
    let mut out = Vec::new();
    let ItemData::Fn(sig, _) = &it.data else {
        return Ok(out);
    };
    let pool = cx.names.pool.types();
    let name = if sig.suspends { "main!" } else { "main" };
    if !sig.params.is_empty() || !sig.generics.is_empty() {
        out.push(EntryFinding {
            at: EntryAt::Name,
            code: Code::EntryPointParameters,
            message: format!(
                "the entry point `{name}` takes no parameters and no generic parameters"
            ),
        });
        return Ok(out);
    }
    // A poison key stands for a key whose name the resolver reported.
    for key in pool
        .row_data(sig.row)
        .keys
        .into_iter()
        .filter(|&k| k != Ty::POISON)
    {
        let bare = key;
        let def = match pool.get(bare) {
            TyData::TraitValue { def, .. } => def,
            _ => DefId::NONE,
        };
        if def == DefId::NONE || !host.contains(&def) {
            out.push(EntryFinding {
                at: if def == DefId::NONE {
                    EntryAt::Name
                } else {
                    EntryAt::Key(def)
                },
                code: Code::NonhostEntryRequirement,
                message: format!(
                    "`{}` is not a host capability trait of the runtime profile, so the entry point `{name}` cannot require it",
                    hd_iface::show_ty(&cx.names, key)
                ),
            });
        }
    }
    if pool.has_poison(sig.ret) {
        return Ok(out);
    }
    let mut findings = Vec::new();
    let mut hc = ItemCheck::new(cx, it, &mut findings);
    let termination = pool.bare_trait(cx.names.known.termination);
    let fails = hc.fails(sig.ret, termination, 0)?;
    // A proof too deep is at the result, one out of fuel on the function.
    out.extend(findings.into_iter().map(|f| EntryFinding {
        at: if f.code == Code::ItemTooComplex {
            EntryAt::Name
        } else {
            EntryAt::Result
        },
        code: f.code,
        message: f.message,
    }));
    if fails {
        out.push(EntryFinding {
            at: EntryAt::Result,
            code: Code::UnsatisfiedTraitBound,
            message: format!(
                "{} does not implement `Termination`, so the entry point `{name}` cannot return it",
                hd_iface::show_ty(&cx.names, sig.ret)
            ),
        });
    }
    Ok(out)
}

/// The parameter environment of an item: its own parameters' bounds,
/// after its owner's (an impl's parameters, or a trait's `Self` bounded
/// by the trait and the trait's parameters).
fn environment(cx: &HeaderCx<'_>, it: &Item) -> ParamEnv {
    let pool = cx.names.pool.types();
    let mut env = ParamEnv::default();
    let generics = |owner: DefId, gs: &[Generic], offset: u16, env: &mut ParamEnv| {
        for (i, g) in gs.iter().enumerate() {
            if g.row {
                continue;
            }
            let index = offset + u16::try_from(i).unwrap_or(u16::MAX);
            let p = pool.intern_ty(&TyData::Param(ParamRef { owner, index }));
            for b in &g.bounds {
                add_bound(cx.lookup, pool, env, (p, *b));
            }
        }
    };
    let owner = |owner: DefId, env: &mut ParamEnv| {
        let Some(o) = cx.lookup.item(owner) else {
            return;
        };
        if let ItemData::Trait(_) = o.data {
            let (s, tv) = trait_identity(pool, owner, &o.generics);
            add_bound(cx.lookup, pool, env, (s, tv));
            generics(owner, &o.generics, 1, env);
        } else {
            generics(owner, &o.generics, 0, env);
        }
    };
    match &it.data {
        ItemData::Method { owner: o, sig, .. } => {
            owner(*o, &mut env);
            generics(it.def, &sig.generics, 0, &mut env);
        }
        ItemData::Fn(sig, _) => generics(it.def, &sig.generics, 0, &mut env),
        ItemData::Trait(_) => owner(it.def, &mut env),
        ItemData::Alias { .. } => generics(cx.names.known.alias_params, &it.generics, 0, &mut env),
        ItemData::AssocType { .. }
        | ItemData::Struct(..)
        | ItemData::Enum { .. }
        | ItemData::Impl { .. }
        | ItemData::Newtype(..)
        | ItemData::Binding(_)
        | ItemData::Builtin(_) => generics(it.def, &it.generics, 0, &mut env),
    }
    env
}

/// A trait's `Self` and the trait over its own parameters, `Tr[P..]`:
/// the clause its items assume, and the `Self` its written bounds read.
fn trait_identity(pool: Types<'_>, owner: DefId, generics: &[Generic]) -> (Ty, Ty) {
    let s = pool.intern_ty(&TyData::Param(ParamRef { owner, index: 0 }));
    let args: Vec<Ty> = generics
        .iter()
        .enumerate()
        .map(|(i, g)| pool.generic_param(owner, u16::try_from(i + 1).unwrap_or(u16::MAX), g.row))
        .collect();
    let tv = pool.intern_ty(&TyData::TraitValue {
        def: owner,
        args: pool.list(&args),
        bindings: vec![],
    });
    (s, tv)
}

/// A step of [`ItemCheck::check_ty`]'s walk: a type to check; a
/// requirement key, whose key rule is checked first; or the end of a
/// type's walk under an environment, with the number of findings when it
/// began.
enum Work {
    Ty(Ty, u32),
    Key(Ty, u32),
    Clean(Ty, EnvKey, usize),
}

/// One item's goals: its environment, memo and fuel.
pub(crate) struct ItemCheck<'c, 'a> {
    pub(crate) cx: &'c HeaderCx<'a>,
    env: ParamEnv,
    memo: BodyMemo,
    cycles: crate::value::ProjectionCycles<'static>,
    fuel: Fuel,
    item: DefId,
    /// Whether the item is an alias, whose types name its parameters by
    /// position.
    alias: bool,
    out: &'c mut Vec<Finding>,
    /// Whether the fuel ran out: `item-too-complex` is reported, and no
    /// further goal is asked.
    too_complex: bool,
    /// Whether a written type past `hd_base::limits::TYPE_DEPTH` or
    /// `hd_base::limits::REFERENCES` is reported: one `type-too-large`
    /// per item.
    too_deep: bool,
    /// The types whose check reported nothing, by the environment they
    /// were checked under (`EnvKey::EMPTY` for a closed type, which no
    /// environment changes), kept across the items of one stage-B pass.
    /// Aliases with the same parameter bounds share an environment and,
    /// naming their parameters by position, their bodies' nodes: a chain
    /// `type A{i}[S < Source] = (A{i-1}[S], A{i-1}[S])` checks each node
    /// once, not once per alias above it (#1984).
    clean: hd_base::HashSet<(Ty, EnvKey)>,
    /// The value rule's decisions under this pass's lookup and its group
    /// reporters ([`crate::value::InlinePass`]), kept across the items of
    /// one stage-B pass.
    values: crate::value::InlinePass,
    /// [`Self::private_in`]'s answers, kept across the items of one
    /// stage-B pass.
    private: hd_base::HashMap<Ty, Option<DefId>>,
    /// The origin slots of written types (`types.limit.references`),
    /// kept across the items of one stage-B pass.
    slots: crate::dep_results::SlotCounts,
}

impl<'c, 'a> ItemCheck<'c, 'a> {
    /// The clauses the associated-type bounds give each projection inside
    /// `t` (`trait.assoc.bound-use`), added once per projection.
    fn add_projection_clauses(&mut self, pool: Types<'_>, t: Ty) {
        crate::body::add_projection_bounds(self.cx.lookup, pool, &mut self.env, t);
    }

    /// The goals of `it`, under its environment, with a fresh memo and
    /// `cx.fuel`; findings go to `out`.
    fn new(cx: &'c HeaderCx<'a>, it: &Item, out: &'c mut Vec<Finding>) -> Self {
        let env = environment(cx, it);
        ItemCheck {
            cx,
            env,
            memo: BodyMemo::default(),
            cycles: crate::value::ProjectionCycles::default(),
            fuel: Fuel::new(cx.fuel),
            item: it.def,
            alias: matches!(it.data, ItemData::Alias { .. }),
            out,
            too_complex: false,
            too_deep: false,
            clean: hd_base::HashSet::default(),
            values: crate::value::InlinePass::default(),
            private: hd_base::HashMap::default(),
            slots: crate::dep_results::SlotCounts::new(cx.names.known.suspend),
        }
    }
}

impl<'a> ItemCheck<'_, 'a> {
    pub(crate) fn pool(&self) -> Types<'a> {
        self.cx.names.pool.types()
    }

    /// `t` for a message. An alias's types name its parameters by
    /// position ([`hd_iface::KnownItems::alias_params`]); they are shown
    /// by the names the alias writes them with.
    pub(crate) fn show(&self, t: Ty) -> String {
        let _shown = self.alias.then(|| hd_iface::ShowAlias::enter(self.item));
        hd_iface::show_ty(&self.cx.names, t)
    }

    pub(crate) fn report(&mut self, slot: u32, code: Code, message: String) {
        self.out.push(Finding::new(self.item, slot, code, message));
    }

    /// `trait-resolution-depth` once per use, an item's slot: a type past
    /// a depth limit fails each proof and each projection that reaches
    /// it, and the first of them tells the cause. A projection chain of n
    /// bindings needs a proof n deep, so the two come together.
    /// Cost: a scan of this item's findings, on an error only.
    fn report_depth(&mut self, slot: u32, message: String) {
        let item = self.item;
        if (self.out.iter().rev())
            .take_while(|f| f.item == item)
            .any(|f| f.slot == slot && f.code == Code::TraitResolutionDepth)
        {
            return;
        }
        self.report(slot, Code::TraitResolutionDepth, message);
    }

    fn item(&mut self, it: &Item) -> StageResult<()> {
        let exposed = self.exposed(it);
        if exposed {
            self.header_leaks(it);
        }
        self.impl_bindings_leak(it);
        if it
            .value_attrs()
            .is_some_and(|attrs| attrs.not_clone && !attrs.not_copy)
            && self.may_copy(it)
        {
            let name = self.cx.names.display_name(it.def);
            self.report(hd_iface::anchor::NEGATIVE_CLONE_SLOT, Code::InvalidNegativeImpl,
                format!("`{name}` can be `Copy` and must implement `Clone`; declare `impl !Copy for {name}` to opt out of both"));
        }
        // Where the signature's row keys start in `tys`.
        let mut keys_from = usize::MAX;
        let tys: Vec<Ty> = match &it.data {
            ItemData::Fn(s, _) | ItemData::Method { sig: s, .. } => {
                let mut tys = sig_tys(s);
                keys_from = tys.len();
                tys.extend(self.pool().row_data(s.row).keys.iter().copied());
                tys
            }
            ItemData::Struct(fs, _) => fs.iter().map(|f| f.ty).collect(),
            ItemData::Enum {
                shared, variants, ..
            } => shared
                .iter()
                .chain(variants.iter().flat_map(|v| &v.fields))
                .map(|f| f.ty)
                .collect(),
            ItemData::Impl { self_ty, .. } => vec![*self_ty],
            ItemData::Alias { body, .. }
            | ItemData::Newtype(body, ..)
            | ItemData::Binding(body) => {
                vec![*body]
            }
            ItemData::Trait(_) | ItemData::AssocType { .. } | ItemData::Builtin(_) => vec![],
        };
        // The positions that other modules can see: every position of a
        // function or enum, but of data only the `pub` fields and the
        // embedded fields (`module.vis.signature.coverage`).
        let open: Vec<bool> = match &it.data {
            ItemData::Struct(fs, _) => fs.iter().map(|f| f.public || f.embedded).collect(),
            _ => vec![true; tys.len()],
        };
        // Slot 0 is the header; written types of functions, data and
        // enums have their own (`anchor`).
        let positional = matches!(
            it.data,
            ItemData::Fn(_, _)
                | ItemData::Method { .. }
                | ItemData::Struct(_, _)
                | ItemData::Enum { .. }
                | ItemData::Newtype(..)
                | ItemData::Alias { .. }
        );
        // A method's `self` is the impl's or trait's own target, checked
        // once at the header.
        let skip_self = matches!(&it.data, ItemData::Method { sig, .. }
            if sig.receiver);
        for (i, t) in tys.into_iter().enumerate() {
            let slot = if positional {
                u32::try_from(i + 1).unwrap_or(0)
            } else {
                0
            };
            if skip_self && i == 0 {
                continue;
            }
            if i >= keys_from {
                self.check_key(t, slot);
            }
            if exposed && open.get(i).copied().unwrap_or(true) {
                self.leak(t, slot);
            }
            self.check_ty(t, slot)?;
        }
        // A bounded alias's uses, which expansion leaves no trace of
        // (`trait.bound.unsatisfied`): each distinct one once.
        for u in &it.alias_uses {
            crate::work::alias_use();
            let goals = crate::written_bounds::of_bounds(self.pool(), &u.goals);
            self.arg_bounds(goals, u.slot)?;
        }
        if let ItemData::Fn(sig, attrs) = &it.data
            && attrs.auto_closing
            && self.fails_ref(
                TraitRef {
                    trait_: self.cx.names.known.auto_closing,
                    self_ty: sig.ret,
                    args: TyList::EMPTY,
                },
                u32::try_from(sig.params.len() + 1).unwrap_or(0),
            )?
        {
            let message = format!(
                "an `@auto_closing` function must return an AutoClosing value, but {} does not implement AutoClosing",
                self.show(sig.ret)
            );
            self.report(
                u32::try_from(sig.params.len() + 1).unwrap_or(0),
                Code::UnsatisfiedTraitBound,
                message,
            );
        }
        // R1 and R2 on each method of a remote trait (`module.remote.r1.*`).
        if let ItemData::Method { owner, sig, .. } = &it.data
            && matches!(
                self.cx.lookup.item(*owner).map(|o| &o.data),
                Some(ItemData::Trait(_))
            )
            && crate::remote::is_remote_trait(
                self.cx.lookup,
                self.pool(),
                self.cx.names.known,
                *owner,
            )
        {
            self.remote_method(sig)?;
        }
        // `fn.crossing.parameter.marker`: a marker bound names a marker.
        if let ItemData::Fn(sig, _) | ItemData::Method { sig, .. } = &it.data {
            let marker = self.cx.names.known.marker;
            for c in &sig.crossing {
                let is_marker = self.cx.lookup.item(c.marker).is_some_and(|t| {
                    t.supertraits().iter().any(|&s| {
                        matches!(self.pool().get(s), TyData::TraitValue { def, .. } if def == marker)
                    })
                });
                if c.marker != DefId::NONE && !is_marker {
                    let message = "a crossing parameter's bound names a marker, a trait that extends `Marker`, such as `Send` or `Wire`".to_owned();
                    self.report(u32::from(c.param) + 1, Code::InvalidMarkerTrait, message);
                }
            }
        }
        self.value_item(it);
        // The bounds the item writes are written types too
        // (`trait.bound.no-implied.positions`); they report at the header.
        let gens: &[Generic] = match &it.data {
            ItemData::Fn(s, _) | ItemData::Method { sig: s, .. } => &s.generics,
            _ => &it.generics,
        };
        let (owner, offset) = match &it.data {
            ItemData::Trait(_) => (it.def, 1),
            ItemData::Alias { .. } => (self.cx.names.known.alias_params, 0),
            _ => (it.def, 0),
        };
        for (i, g) in gens.iter().enumerate().filter(|(_, g)| !g.row) {
            let index = offset + u16::try_from(i).unwrap_or(u16::MAX);
            let p = self
                .pool()
                .intern_ty(&TyData::Param(ParamRef { owner, index }));
            for b in &g.bounds {
                self.check_bound(p, *b)?;
            }
        }
        // A default satisfies its parameter's bounds
        // (`types.generic.default.bound`); only certain failures report,
        // at the header.
        for g in gens.iter().filter(|g| !g.row) {
            let Some(d) = g.default else {
                continue;
            };
            for (i, b) in g.bounds.iter().enumerate() {
                let TyData::TraitValue { def, args, .. } = self.pool().get(*b) else {
                    continue;
                };
                let tref = TraitRef {
                    trait_: def,
                    self_ty: d,
                    args,
                };
                let own = g.bound_lifetimes.get(i).map_or(&[][..], Vec::as_slice);
                let (code, message) = match self.answer_ref(tref, 0)? {
                    Answer::Fails(_) => (Code::UnsatisfiedTraitBound, "does not implement"),
                    // A proof's outlives requirements hold of the lifetimes
                    // the default writes (`ref.generic.static.impl`).
                    Answer::Holds { obligations, .. }
                        if self.default_escapes(
                            (d, &g.default_lifetimes),
                            (args, own),
                            &obligations,
                        )? =>
                    {
                        let message = "does not outlive the lifetime required by";
                        (Code::LocalReferenceEscapes, message)
                    }
                    Answer::Holds { .. }
                    | Answer::Candidates(_)
                    | Answer::Stalled { .. }
                    | Answer::Overflow
                    | Answer::OutOfFuel => continue,
                };
                let bound = if code == Code::LocalReferenceEscapes {
                    "its bound".to_owned()
                } else {
                    self.show(*b)
                };
                let mut message = format!("the default {} {message} {bound}", self.show(d));
                if code == Code::UnsatisfiedTraitBound {
                    message.push_str(crate::written_bounds::float_order_note(
                        self.pool(),
                        self.cx.names.known.ord,
                        d,
                        *b,
                    ));
                }
                self.report(0, code, message);
                break;
            }
        }
        match &it.data {
            ItemData::Trait(t) => {
                let (this, identity) = trait_identity(self.pool(), it.def, &it.generics);
                for s in &t.supers {
                    self.check_bound(this, *s)?;
                }
                // `type Next < Src[Need[bool]]`: an associated type's
                // bounds are written types (`trait.bound.no-implied.positions`),
                // checked under the trait's environment and reported at
                // the trait.
                for &(_, a) in &t.assoc {
                    let Some(ItemData::AssocType { bounds, .. }) =
                        self.cx.lookup.item(a).map(|i| &i.data)
                    else {
                        continue;
                    };
                    let TyData::TraitValue { args, .. } = self.pool().get(identity) else {
                        continue;
                    };
                    let projection = self.pool().intern_ty(&TyData::Assoc {
                        assoc: a,
                        trait_: it.def,
                        self_ty: this,
                        args,
                    });
                    for b in bounds {
                        self.check_bound(projection, *b)?;
                    }
                }
            }
            ItemData::Impl { trait_args, .. } => {
                for a in self.pool().list_items(*trait_args) {
                    self.check_ty(*a, 0)?;
                }
            }
            // Their written types are the signature's and fields' above;
            // an associated type's bounds are its trait's.
            ItemData::AssocType { .. }
            | ItemData::Fn(..)
            | ItemData::Method { .. }
            | ItemData::Struct(..)
            | ItemData::Enum { .. }
            | ItemData::Alias { .. }
            | ItemData::Newtype(..)
            | ItemData::Binding(_)
            | ItemData::Builtin(_) => {}
        }
        let ItemData::Impl {
            trait_,
            trait_args,
            self_ty,
            kind,
            by,
            ..
        } = &it.data
        else {
            return Ok(());
        };
        if *trait_ == DefId::NONE
            || !kind.is_impl()
            || matches!(kind, ImplKind::TupleTemplate | ImplKind::UnionTemplate)
        {
            return Ok(());
        }
        let written = self.pool().intern_ty(&TyData::TraitValue {
            def: *trait_,
            args: *trait_args,
            bindings: vec![],
        });
        self.trait_arg_bounds(*self_ty, written, 0)?;
        if *trait_ == self.cx.names.known.drop_trait {
            self.drop_on_copy(*self_ty);
        }
        if *trait_ == self.cx.names.known.auto_closing {
            let sync = self.holds_protocol(*self_ty, self.cx.names.known.disposable)?;
            let asynchronous =
                self.holds_protocol(*self_ty, self.cx.names.known.async_disposable)?;
            if !sync && !asynchronous {
                let message = format!(
                    "{} implements AutoClosing but neither Disposable nor AsyncDisposable",
                    self.show(*self_ty)
                );
                self.report(0, Code::MissingSupertraitImplementation, message);
            }
        }
        // A local impl's supertraits are those implemented where it is
        // declared, which its body's checker asks (`local_supertraits`).
        if !self.cx.names.is_local(it.def) {
            self.supertraits(it)?;
        }
        self.assoc_bounds(it)?;
        if *kind == ImplKind::Delegated
            && let Some(by) = by
        {
            let tv = self.pool().intern_ty(&TyData::TraitValue {
                def: *trait_,
                args: *trait_args,
                bindings: vec![],
            });
            self.delegation(it, (*trait_, tv), *by)?;
        }
        Ok(())
    }

    /// `module.rt.drop.not-copy`: the declaration a `Drop` impl targets
    /// is not `Copy` for any type arguments. It is judged once, on its
    /// identity instance `D[P..]`, as Rust's `Drop` impl check judges the
    /// item rather than an instance: the `Copy` row's walk leaves the
    /// parameters, so `Wrap[T]` holding a `T` can be `Copy` whatever `T`
    /// is declared. Cost: one walk of the declaration's member types per
    /// `Drop` impl.
    fn drop_on_copy(&mut self, self_ty: Ty) {
        let pool = self.pool();
        let Some((def, _)) = pool.adt(self_ty) else {
            return;
        };
        let Some(decl) = self.cx.lookup.item(def) else {
            return;
        };
        if self.may_copy(decl) {
            let name = self.cx.names.display_name(def);
            let message = format!(
                "`{name}` implements `Drop` but can be `Copy`, and a copy would run the hook again; declare `impl !Copy for {name}`"
            );
            self.report(0, Code::DropOnCopyType, message);
        }
    }

    /// Drop and a negative Clone both require that no instance can copy.
    fn may_copy(&mut self, decl: &Item) -> bool {
        let pool = self.pool();
        let def = decl.def;
        let args: Vec<Ty> = (decl.generics.iter().enumerate())
            .map(|(i, g)| pool.generic_param(def, u16::try_from(i).unwrap_or(u16::MAX), g.row))
            .collect();
        let identity = pool.intern_ty(&TyData::Adt(AdtId::Declared(def), pool.list(&args)));
        let decls = self.cx.decls(&mut self.values.local);
        hd_types::sealed::may_copy(pool, &decls, identity)
    }

    /// Whether the item is part of what other modules see: a `pub`
    /// declaration, a member of a `pub` trait, or a `pub` inherent method of
    /// a type that is itself visible. An implementation is not a declaration
    /// of its own, and its signature is its trait's.
    fn exposed(&self, it: &Item) -> bool {
        let lookup = self.cx.lookup;
        match &it.data {
            ItemData::Impl { .. } => false,
            ItemData::AssocType { owner, .. } => lookup.item(*owner).is_some_and(|o| o.public),
            ItemData::Method { owner, .. } => match lookup.item(*owner).map(|o| &o.data) {
                Some(ItemData::Trait(_)) => it.public,
                Some(ItemData::Impl {
                    trait_, self_ty, ..
                }) if *trait_ == DefId::NONE => {
                    it.public
                        && !matches!(self.pool().get(*self_ty),
                            TyData::Adt(AdtId::Declared(def), _) if self.is_private(def))
                }
                _ => false,
            },
            _ => it.public,
        }
    }

    /// An implementation of a public trait for a public target is visible
    /// to other modules, so a type it binds to an associated type may not
    /// reach a module-private declaration (`module.vis.signature.coverage`).
    /// An impl whose trait, trait arguments or target is private stays
    /// unchecked.
    fn impl_bindings_leak(&mut self, it: &Item) {
        let ItemData::Impl {
            trait_,
            trait_args,
            self_ty,
            assoc,
            kind,
            ..
        } = &it.data
        else {
            return;
        };
        if *trait_ == DefId::NONE || !kind.is_impl() || self.is_private(*trait_) {
            return;
        }
        let pool = self.pool();
        let open: Vec<Ty> = pool
            .list_items(*trait_args)
            .iter()
            .chain([self_ty])
            .copied()
            .collect();
        if open.into_iter().any(|t| self.private_in(t).is_some()) {
            return;
        }
        for (slot, &(_, t)) in (1u32..).zip(assoc) {
            self.leak(t, slot);
        }
    }

    /// Whether `def` is a declaration of the module that no other module
    /// can use.
    fn is_private(&self, def: DefId) -> bool {
        self.cx.lookup.item(def).is_some_and(|i| !i.public)
    }

    /// The first module-private declaration that the written type `t`
    /// reaches, nested types, union members, arguments and requirement
    /// keys included: a type's own declaration first, then its parts in
    /// order, the parts [`hd_iface::ty_parts`] gives every type form. A walk of the
    /// types not asked before in this stage-B pass, with its own stack,
    /// each type's answer after its parts', so a header costs its own
    /// types, not each alias's expansion again (#1825).
    fn private_in(&mut self, t: Ty) -> Option<DefId> {
        if let Some(&found) = self.private.get(&t) {
            return found;
        }
        let pool = self.cx.names.pool;
        let mut stack = vec![(t, false)];
        let (mut defs, mut parts) = (Vec::new(), Vec::new());
        while let Some((u, ready)) = stack.pop() {
            if !ready && self.private.contains_key(&u) {
                continue;
            }
            hd_iface::ty_parts(pool, u, &mut defs, &mut parts);
            if ready {
                let found = defs
                    .iter()
                    .copied()
                    .find(|&d| self.is_private(d))
                    .or_else(|| {
                        parts
                            .iter()
                            .find_map(|p| self.private.get(p).copied().flatten())
                    });
                self.private.insert(u, found);
            } else {
                crate::work::header_type();
                stack.push((u, true));
                stack.extend(parts.iter().rev().map(|&p| (p, false)));
            }
            defs.clear();
            parts.clear();
        }
        self.private.get(&t).copied().flatten()
    }

    /// A written type of a public signature may not reach a module-private
    /// declaration (`module.vis.signature`): one error for the position, at
    /// the first such declaration.
    fn leak(&mut self, t: Ty, slot: u32) {
        let Some(def) = self.private_in(t) else {
            return;
        };
        let message = format!(
            "`{}` is private, so the public `{}` cannot name it in its signature",
            self.cx.names.display_name(def),
            self.cx.names.display_name(self.item)
        );
        self.report(slot, Code::PrivateTypeLeak, message);
        let hide = match self.cx.lookup.item(self.item).map(|item| &item.data) {
            Some(ItemData::Method { owner, .. })
                if matches!(
                    self.cx.lookup.item(*owner).map(|item| &item.data),
                    Some(ItemData::Trait { .. })
                ) =>
            {
                *owner
            }
            _ => self.item,
        };
        let hidden = match self.cx.lookup.item(hide).map(|item| &item.data) {
            Some(ItemData::Impl {
                self_ty, trait_, ..
            }) => {
                // An impl's publicness belongs to its trait and target
                // (`module.vis.signature.coverage`), not an impl modifier.
                let target = match self.pool().get(*self_ty) {
                    TyData::Adt(AdtId::Declared(def), _) => def,
                    _ => DefId::NONE,
                };
                [target, *trait_]
            }
            _ => [hide, DefId::NONE],
        };
        let mut fixes = vec![(def, true)];
        fixes.extend(
            hidden
                .into_iter()
                .filter(|&owner| owner != DefId::NONE)
                .map(|owner| (owner, false)),
        );
        fixes.retain(|(owner, _)| self.cx.lookup.own_index.contains_key(owner));
        if let Some(finding) = self.out.last_mut() {
            finding.visibility_fix = fixes;
        }
    }

    /// The bounds, defaults and supertraits of a public declaration's
    /// header, each a position of its own at the header.
    fn header_leaks(&mut self, it: &Item) {
        let mut tys: Vec<Ty> = Vec::new();
        let mut gens = |gs: &[Generic]| {
            for g in gs {
                tys.extend(g.bounds.iter().copied());
                tys.extend(g.default);
            }
        };
        gens(&it.generics);
        match &it.data {
            ItemData::Fn(s, _) | ItemData::Method { sig: s, .. } => gens(&s.generics),
            // Their parameters are `it.generics`, read above.
            ItemData::Struct(..)
            | ItemData::Enum { .. }
            | ItemData::Trait(_)
            | ItemData::Impl { .. }
            | ItemData::AssocType { .. }
            | ItemData::Alias { .. }
            | ItemData::Newtype(..)
            | ItemData::Binding(_)
            | ItemData::Builtin(_) => {}
        }
        match &it.data {
            ItemData::Trait(t) => tys.extend(t.supers.iter().copied()),
            ItemData::AssocType { bounds, .. } => tys.extend(bounds.iter().copied()),
            // No supertraits or bounds of their own; their signature,
            // field and body types are the positions `item` checks.
            ItemData::Fn(..)
            | ItemData::Method { .. }
            | ItemData::Struct(..)
            | ItemData::Enum { .. }
            | ItemData::Impl { .. }
            | ItemData::Alias { .. }
            | ItemData::Newtype(..)
            | ItemData::Binding(_)
            | ItemData::Builtin(_) => {}
        }
        for t in tys {
            self.leak(t, 0);
        }
    }

    /// An impl's target must implement each supertrait of its trait
    /// (`trait.super.impl-bounds`). A derived implementation of a trait
    /// with no template derives nothing: `@derive` reports
    /// `underivable-trait` for it (`annot.derive.other`), so no
    /// supertrait error follows.
    fn supertraits(&mut self, it: &Item) -> StageResult<()> {
        let ItemData::Impl {
            trait_,
            trait_args,
            self_ty,
            kind,
            ..
        } = &it.data
        else {
            return Ok(());
        };
        // A newtype derives through its base type instead, with no
        // template (`trait.derive.newtype.*`).
        let newtype = match self.pool().get(*self_ty) {
            TyData::Adt(AdtId::Declared(def), _) if def.get().is_some() => self
                .cx
                .lookup
                .item(def)
                .is_some_and(|i| matches!(i.data, ItemData::Newtype(..))),
            _ => false,
        };
        if *kind == ImplKind::Derived
            && !newtype
            && hd_iface::lower::template_of(self.cx.lookup, *trait_).is_none()
        {
            return Ok(());
        }
        let declared = match self.cx.lookup.item(*trait_).map(|i| &i.data) {
            Some(ItemData::Trait(t)) => Some((t.supers.clone(), t.super_lifetimes.clone())),
            _ => None,
        };
        let (patterns, lifetimes) = declared.unwrap_or_default();
        let ItemData::Impl { self_lifetimes, .. } = &it.data else {
            return Ok(());
        };
        for (i, s) in self
            .supers(*trait_, *trait_args, *self_ty)
            .into_iter()
            .enumerate()
        {
            // A written supertrait's outlives requirements hold of the
            // impl's written lifetimes; the implied `Copy` has none.
            if let Some(&pattern) = patterns.get(i) {
                let own = lifetimes.get(i).map_or(&[][..], Vec::as_slice);
                if self.escapes(it, (*self_ty, self_lifetimes), (pattern, s), own)? {
                    let message = format!(
                        "the implementation for {} does not satisfy the lifetime required by its supertrait {}",
                        self.show(*self_ty),
                        self.show(s)
                    );
                    self.report(0, Code::LocalReferenceEscapes, message);
                    continue;
                }
            }
            if self.fails(*self_ty, s, 0)? {
                let message = format!(
                    "{} implements {} but not {}",
                    self.show(*self_ty),
                    self.cx.names.display_name(*trait_),
                    self.show(s)
                );
                self.report(0, Code::MissingSupertraitImplementation, message);
            } else {
                self.super_bindings(*trait_, *self_ty, s);
            }
        }
        Ok(())
    }

    /// Each associated type a written implementation binds implements
    /// the bounds its trait declares on it (`trait.assoc.bound-impl`).
    fn assoc_bounds(&mut self, it: &Item) -> StageResult<()> {
        let ItemData::Impl {
            trait_,
            trait_args,
            self_ty,
            assoc,
            assoc_lifetimes,
            kind: ImplKind::Written,
            ..
        } = &it.data
        else {
            return Ok(());
        };
        let pool = self.pool();
        let args = pool.list_items(*trait_args);
        for (k, (a, bound_to)) in assoc.iter().enumerate() {
            self.check_ty(*bound_to, 0)?;
            let Some(ItemData::AssocType {
                bounds,
                bound_lifetimes,
                ..
            }) = self.cx.lookup.item(*a).map(|i| &i.data)
            else {
                continue;
            };
            for (index, &pattern) in bounds.clone().iter().enumerate() {
                let b = pool.subst_trait_params(pattern, *trait_, Some(*self_ty), args);
                if pool.has_poison(*bound_to) {
                    continue;
                }
                let subject = assoc_lifetimes.get(k).map_or(&[][..], Vec::as_slice);
                let own = bound_lifetimes.get(index).map_or(&[][..], Vec::as_slice);
                if self.escapes(it, (*bound_to, subject), (pattern, b), own)? {
                    let message = format!(
                        "the assigned type {} does not satisfy the lifetime required by {}",
                        self.show(*bound_to),
                        self.show(b)
                    );
                    self.report(0, Code::LocalReferenceEscapes, message);
                    continue;
                }
                if !self.fails(*bound_to, b, 0)? {
                    self.assoc_bound_bindings(*self_ty, *a, *bound_to, b)?;
                    continue;
                }
                let mut message = format!(
                    "{} binds `{}` to {}, which does not implement {}",
                    self.show(*self_ty),
                    self.cx.names.display_name(*a),
                    self.show(*bound_to),
                    self.show(b)
                );
                message.push_str(crate::written_bounds::float_order_note(
                    self.pool(),
                    self.cx.names.known.ord,
                    *bound_to,
                    b,
                ));
                self.report(0, Code::UnsatisfiedTraitBound, message);
            }
        }
        Ok(())
    }

    /// Whether `subject` (with the lifetime its slots write) implements
    /// bound `b`, declared in the trait as `pattern` whose own slots write
    /// `own`, only by a `'static` requirement a written lifetime of the
    /// impl does not meet (`ref.generic.static.impl`): an associated
    /// type's bound (`trait.assoc.bound-impl`) or a supertrait
    /// (`trait.super.impl-bounds`). A bound's own slot writes a trait
    /// lifetime, the impl's by `trait_lifetimes`; `Self` and a trait
    /// parameter write the impl's target and trait argument lifetimes.
    ///
    /// Cost: one goal, answered from the memo, and one walk of its proof.
    fn escapes(
        &mut self,
        it: &Item,
        (bound_to, subject): (Ty, &[u16]),
        (pattern, b): (Ty, Ty),
        own: &[u16],
    ) -> StageResult<bool> {
        let pool = self.pool();
        let (
            ItemData::Impl {
                trait_,
                trait_args,
                trait_lifetimes,
                self_lifetimes,
                trait_slots,
                ..
            },
            Some((bound_trait, args)),
            Some((_, declared_args)),
        ) = (&it.data, pool.trait_value(b), pool.trait_value(pattern))
        else {
            return Ok(false);
        };
        let tref = TraitRef {
            trait_: bound_trait,
            self_ty: bound_to,
            args,
        };
        let Answer::Holds { obligations, .. } = self.answer_ref(tref, 0)? else {
            return Ok(false);
        };
        if obligations.is_empty() {
            return Ok(false);
        }
        let trait_arg_slots: Vec<usize> = (pool.list_items(*trait_args).iter())
            .scan(0, |at, &t| {
                Some(std::mem::replace(at, *at + pool.ref_slots(t)))
            })
            .collect();
        let written = |w: Written| match w {
            Written::Declared(d) => match own.get(d).copied().unwrap_or(0) {
                0 => 0,
                hd_iface::STATIC_LIFETIME => u32::from(hd_iface::STATIC_LIFETIME),
                l => trait_lifetimes
                    .get(usize::from(l) - 1)
                    .map_or(0, |&l| u32::from(l)),
            },
            Written::Param(p, s) if p.owner == *trait_ && p.index == 0 => {
                self_lifetimes.get(s).map_or(0, |&l| u32::from(l))
            }
            Written::Param(p, s) if p.owner == *trait_ => (trait_arg_slots
                .get(usize::from(p.index) - 1))
            .and_then(|&at| trait_slots.get(at + s))
            .map_or(0, |&l| u32::from(l)),
            Written::Param(..) => 0,
        };
        let declared = goal_tuple(pool, bound_to, declared_args);
        let goal = goal_tuple(pool, bound_to, args);
        let tables = (
            self.cx.lookup,
            Impls::Owned(self.cx.impls),
            self.cx.names.known.suspend,
        );
        written_escapes(
            tables,
            pool,
            &obligations,
            (declared, goal),
            (subject, &written),
        )
    }

    /// Each binding of an associated type's bound holds for the type an
    /// implementation binds (`trait.assoc.bound-impl`): under
    /// `type Next < Walk[Out = i32]`, `type Next = Leaf` needs `Leaf::Out`
    /// to normalize to `i32` under the impl's environment.
    fn assoc_bound_bindings(
        &mut self,
        self_ty: Ty,
        a: DefId,
        bound_to: Ty,
        b: Ty,
    ) -> StageResult<()> {
        for (assoc, got, want) in self.binding_misses(bound_to, b)? {
            let message = format!(
                "{} binds `{}` to {}, whose `{}` is {}, but the bound on `{}` requires `{} = {}`",
                self.show(self_ty),
                self.cx.names.display_name(a),
                self.show(bound_to),
                self.cx.names.display_name(assoc),
                self.show(got),
                self.cx.names.display_name(a),
                self.cx.names.display_name(assoc),
                self.show(want)
            );
            self.report(0, Code::UnsatisfiedTraitBound, message);
        }
        Ok(())
    }

    /// The bindings of the bound `b` that `t`, which implements its
    /// trait, does not meet, as (associated type, `t`'s normalized
    /// projection, normalized binding). Both sides are normalized under
    /// the item's environment, so a projection the item's parameters fix
    /// compares as its binding; a side that does not settle (a cycle, the
    /// depth limit, a stalled goal) is left to the uses that normalize it.
    ///
    /// Cost: per binding, one normalization of each side, each projection
    /// met once (one goal or one clause scan).
    fn binding_misses(&mut self, t: Ty, b: Ty) -> StageResult<Vec<(DefId, Ty, Ty)>> {
        let pool = self.pool();
        let TyData::TraitValue {
            def,
            args,
            bindings,
        } = pool.get(b)
        else {
            return Ok(Vec::new());
        };
        let mut misses = Vec::new();
        for (assoc, want) in bindings {
            let Some(proj) = self.binding_projection(def, args, t, assoc) else {
                continue;
            };
            let mut memo = hd_base::HashMap::default();
            let Some(got) = self.normalize_here(proj, &mut Vec::new(), &mut memo)? else {
                continue;
            };
            let Some(want) = self.normalize_here(want, &mut Vec::new(), &mut memo)? else {
                continue;
            };
            if got != want && !pool.has_poison(got) && !pool.has_poison(want) {
                misses.push((assoc, got, want));
            }
        }
        Ok(misses)
    }

    /// The projection a binding of `assoc` in a bound on trait `def[args]`
    /// names for `self_ty`: through the trait that declares `assoc`, the
    /// bound's trait or one of its supertraits (`trait.binding.inside`).
    fn binding_projection(
        &self,
        def: DefId,
        args: TyList,
        self_ty: Ty,
        assoc: DefId,
    ) -> Option<Ty> {
        let pool = self.pool();
        let ItemData::AssocType { owner, .. } = self.cx.lookup.item(assoc).map(|i| &i.data)? else {
            return None;
        };
        let owner = *owner;
        let args = crate::body::walk_supertraits(
            self.cx.lookup,
            pool,
            (def, args),
            crate::body::Fill::Args(Some(self_ty)),
            |d, args, _| (d == owner).then_some(args),
        )?;
        Some(pool.intern_ty(&TyData::Assoc {
            assoc,
            trait_: owner,
            self_ty,
            args,
        }))
    }

    /// `t` with its projections normalized under the item's environment,
    /// as a body's checker does (`trait.assoc.bound-use`,
    /// `trait.binding.inside`): a trait value's binding, a binding on a
    /// clause of a parameter or a rigid projection, or the binding of the
    /// one impl that holds. `None` when a projection does not settle: it
    /// needs itself again, its chain is deeper than 64, or its goal
    /// stalls or overflows.
    ///
    /// Cost: each distinct projection once per `memo`, one goal or one
    /// clause scan each.
    fn normalize_here(
        &mut self,
        t: Ty,
        stack: &mut Vec<Ty>,
        memo: &mut hd_base::HashMap<Ty, Ty>,
    ) -> StageResult<Option<Ty>> {
        let pool = self.pool();
        if !pool.has_assoc(t) {
            return Ok(Some(t));
        }
        if let Some(&r) = memo.get(&t) {
            return Ok(Some(r));
        }
        if stack.contains(&t) || stack.len() >= hd_base::limits::PROJECTION_DEPTH as usize {
            return Ok(None);
        }
        stack.push(t);
        let r = self.normalize_node(t, stack, memo);
        stack.pop();
        if let Ok(Some(r)) = r {
            memo.insert(t, r);
        }
        r
    }

    fn normalize_node(
        &mut self,
        t: Ty,
        stack: &mut Vec<Ty>,
        memo: &mut hd_base::HashMap<Ty, Ty>,
    ) -> StageResult<Option<Ty>> {
        let pool = self.pool();
        let mut kids = Vec::new();
        pool.children(t, &mut kids);
        let mut done = hd_base::HashMap::default();
        for k in kids {
            let Some(n) = self.normalize_here(k, stack, memo)? else {
                return Ok(None);
            };
            done.insert(k, n);
        }
        let t = pool.map_children(t, &mut Settled(&done));
        let TyData::Assoc {
            assoc,
            trait_,
            self_ty,
            args,
        } = pool.get(t)
        else {
            return Ok(Some(t));
        };
        let name = self.cx.names.display_name(assoc);
        let by_name = |bs: &[(DefId, Ty)], me: &Self| {
            bs.iter()
                .find(|(d, _)| me.cx.names.display_name(*d) == name)
                .map(|(_, b)| *b)
        };
        let value = match pool.get(self_ty) {
            TyData::Ref { inner, .. } => inner,
            _ => self_ty,
        };
        if let TyData::TraitValue { bindings, .. } = pool.get(value) {
            return match by_name(&bindings, self) {
                Some(x) => self.normalize_here(x, stack, memo),
                None => Ok(Some(t)),
            };
        }
        // A parameter's or a rigid projection's clauses: without a binding
        // the projection is rigid and equals only itself.
        if matches!(pool.get(self_ty), TyData::Param(_) | TyData::Assoc { .. }) {
            self.add_projection_clauses(pool, self_ty);
            let found = self.env.clauses_of(self_ty).iter().find_map(|&i| {
                by_name(&self.env.clause_bindings()[i as usize], self).filter(|_| {
                    let cx = (self.cx.lookup, &self.cx.names, pool);
                    crate::body::clause_fixes(cx, &self.env, i, (trait_, args), name)
                })
            });
            return match found {
                Some(x) => self.normalize_here(x, stack, memo),
                None => Ok(Some(t)),
            };
        }
        if !matches!(pool.get(self_ty), TyData::Opaque { .. }) {
            let tref = TraitRef {
                trait_,
                self_ty,
                args,
            };
            // Only a written impl's binding settles the projection; any
            // other answer leaves it to the uses.
            if let Answer::Holds {
                evidence: hd_types::solver::Evidence::Impl { row, args: ia },
                ..
            } = self.answer_ref(tref, 0)?
                && let Some(table) = Impls::Owned(self.cx.impls).table(row.module)
                && let Some((_, b)) = table.assoc[row.row as usize]
                    .iter()
                    .find(|(d, _)| *d == assoc)
            {
                let x = pool.subst_owner(*b, table.def[row.row as usize], pool.list_items(ia));
                return self.normalize_here(x, stack, memo);
            }
        }
        Ok(None)
    }

    /// The target's implementation of the supertrait `s` binds each
    /// associated type its supertrait list fixes to that type
    /// (`trait.binding.super.mismatch`). A binding that depends on a type
    /// parameter is left as it is.
    fn super_bindings(&mut self, trait_: DefId, self_ty: Ty, s: Ty) {
        let pool = self.pool();
        let TyData::TraitValue {
            def,
            args,
            bindings,
        } = pool.get(s)
        else {
            return;
        };
        let impls = Impls::Owned(self.cx.impls);
        for (assoc, want) in bindings {
            let proj = pool.intern_ty(&TyData::Assoc {
                assoc,
                trait_: def,
                self_ty,
                args,
            });
            let (got, want) = match (
                hd_types::solver::normalize_concrete(pool, impls, proj),
                hd_types::solver::normalize_concrete(pool, impls, want),
            ) {
                (Ok(got), Ok(want)) => (got, want),
                (Err(e), _) | (_, Err(e)) => {
                    let message = crate::value::projection_too_deep(&self.show(e.head));
                    self.report_depth(0, message);
                    continue;
                }
            };
            let open = |t: Ty| pool.has_assoc(t) || pool.has_param(t) || pool.has_poison(t);
            if got != want && !open(got) && !open(want) {
                let message = format!(
                    "{} implements {} with `{}` as {}, but {} requires {}",
                    self.show(self_ty),
                    self.cx.names.display_name(def),
                    self.cx.names.display_name(assoc),
                    self.show(got),
                    self.cx.names.display_name(trait_),
                    self.show(want)
                );
                self.report(0, Code::MissingSupertraitImplementation, message);
            }
        }
    }

    /// A derived newtype's base type must implement the derived trait
    /// (`trait.derive.newtype.requires`); one that does not is an error at
    /// the base type (`trait.derive.newtype.requires.error`).
    fn derived_newtype(&mut self, self_ty: Ty, tv: Ty) -> StageResult<()> {
        let pool = self.pool();
        let Some((def, args)) = pool.adt(self_ty) else {
            return Ok(());
        };
        let Some(ItemData::Newtype(inner, ..)) = self.cx.lookup.item(def).map(|i| &i.data) else {
            return Ok(());
        };
        let args = pool.list_items(args);
        let base = pool.subst_owner(*inner, def, args);
        if !self.fails(base, tv, 1)? {
            return Ok(());
        }
        let TyData::TraitValue { def: trait_, .. } = pool.get(tv) else {
            return Ok(());
        };
        let message = format!(
            "the base type {} of {} does not implement {}, so {} cannot derive it",
            self.show(base),
            self.show(self_ty),
            self.cx.names.display_name(trait_),
            self.show(self_ty)
        );
        // The derived implementation's slot 1 is the base type.
        self.report(1, Code::DeriveFieldMissingTrait, message);
        Ok(())
    }

    /// The supertraits of `trait_[args]`, `Self` replaced by `self_ty`.
    /// `Copy` is among them only when written or implied by one
    /// (`ref.copy.trait.explicit`).
    fn supers(&self, trait_: DefId, args: TyList, self_ty: Ty) -> Vec<Ty> {
        let pool = self.pool();
        let Some(it) = self.cx.lookup.item(trait_) else {
            return Vec::new();
        };
        let ItemData::Trait(t) = &it.data else {
            return Vec::new();
        };
        let args = pool.list_items(args);
        t.supers
            .iter()
            .map(|s| pool.subst_trait_params(*s, trait_, Some(self_ty), args))
            .collect()
    }

    /// Whether `t` provably does not implement the trait value `bound`
    /// under the item's environment: the solver answers `Fails`. A proof
    /// deeper than 64 bounds reports `trait-resolution-depth` at `slot`
    /// (`trait.bound.depth.limit`) and is not a failure. A goal that runs
    /// out of fuel is one `item-too-complex` on the item, at its header
    /// (`fn.limit.complexity.error`), and no goal is asked after it.
    fn fails(&mut self, t: Ty, bound: Ty, slot: u32) -> StageResult<bool> {
        let pool = self.pool();
        let TyData::TraitValue { def, args, .. } = pool.get(bound) else {
            return Ok(false);
        };
        self.fails_ref(
            TraitRef {
                trait_: def,
                self_ty: t,
                args,
            },
            slot,
        )
    }

    /// Whether the static requirements a proof of default `d`'s bound
    /// carries reach a lifetime `written` gives it other than `'static`:
    /// the shared walk with the default's written lifetimes as origins.
    fn default_escapes(
        &self,
        (d, written): (Ty, &[u16]),
        (args, own): (TyList, &[u16]),
        obligations: &hd_types::solver::RegionObligations,
    ) -> StageResult<bool> {
        if obligations.is_empty() {
            return Ok(false);
        }
        let pool = self.pool();
        // An elided lifetime is the default's own, never `'static`: an id
        // past every place in scope, and short of `'static`'s.
        let elided = hd_iface::STATIC_LIFETIME - 1;
        let refs = pool.ref_slots(d);
        let subject: Vec<u16> = (0..refs)
            .map(|k| {
                written
                    .get(k)
                    .copied()
                    .filter(|&l| l != 0)
                    .unwrap_or(elided)
            })
            .chain(written.iter().skip(refs).copied())
            .collect();
        let goal = goal_tuple(pool, d, args);
        let written = |w: Written| match w {
            Written::Declared(k) => own.get(k).map_or(0, |&l| u32::from(l)),
            Written::Param(..) => 0,
        };
        let tables = (
            self.cx.lookup,
            Impls::Owned(self.cx.impls),
            self.cx.names.known.suspend,
        );
        written_escapes(
            tables,
            pool,
            obligations,
            (goal, goal),
            (&subject, &written),
        )
    }

    /// Whether a written bound goal provably fails under the item's
    /// environment. This is [`Self::fails`] after the bound is substituted.
    pub(crate) fn fails_ref(&mut self, tref: TraitRef, slot: u32) -> StageResult<bool> {
        Ok(matches!(self.answer_ref(tref, slot)?, Answer::Fails(_)))
    }

    /// Solves one header goal, reporting the shared depth and fuel failures.
    fn answer_ref(&mut self, tref: TraitRef, slot: u32) -> StageResult<Answer> {
        if self.too_complex {
            return Ok(Answer::OutOfFuel);
        }
        let pool = self.pool();
        let t = tref.self_ty;
        let def = tref.trait_;
        let inner = t;
        if inner == Ty::NEVER {
            return Ok(Answer::Holds {
                obligations: hd_types::solver::RegionObligations::default(),
                evidence: hd_types::solver::Evidence::Poison,
                learned: Vec::new(),
            });
        }
        self.add_projection_clauses(pool, tref.self_ty);
        for &a in pool.list_items(tref.args) {
            self.add_projection_clauses(pool, a);
        }
        let goal = Goal::Implements {
            tref,
            bindings: vec![],
        };
        let decls = self.cx.decls(&mut self.values.local);
        self.env.renew_key(self.cx.global);
        let mut scx = SolveCx {
            pool,
            env: &self.env,
            universe: self.cx.impls.universe,
            impls: Impls::Owned(self.cx.impls),
            decls: &decls,
            body_memo: &mut self.memo,
            global: self.cx.global,
        };
        let answer = self.cx.solver.solve(&mut scx, &goal, &mut self.fuel)?;
        if matches!(answer, Answer::Overflow) {
            let message = format!(
                "the proof that {} implements {} needs more than 64 nested bounds",
                self.show(t),
                self.cx.names.display_name(def)
            );
            self.report_depth(slot, message);
        }
        if matches!(answer, Answer::OutOfFuel) {
            self.too_complex = true;
            self.report(0, Code::ItemTooComplex, TOO_COMPLEX.to_owned());
        }
        Ok(answer)
    }

    /// Whether `self_ty` implements a cleanup protocol for some requirement
    /// row. The existential row lives in this one header probe's local pool.
    /// A proof past the depth limit, or an item already past its fuel,
    /// counts as holding: that error is the answer, and no
    /// `missing-supertrait-implementation` follows it.
    fn holds_protocol(&mut self, self_ty: Ty, trait_: DefId) -> StageResult<bool> {
        if self.too_complex {
            return Ok(true);
        }
        // The self type is the header's, so its projections' clauses are
        // interned in the shared pool, never in this probe's local one.
        self.add_projection_clauses(self.cx.names.pool.types(), self_ty);
        let local = hd_types::LocalPool::new();
        let pool = Types::with_local(self.cx.names.pool, &local);
        let row = pool.intern_ty(&TyData::Infer(InferVar::from_raw(0)));
        let goal = Goal::Implements {
            tref: TraitRef {
                trait_,
                self_ty,
                args: pool.list(&[row]),
            },
            bindings: vec![],
        };
        let decls = self.cx.decls(&mut self.values.local);
        self.env.renew_key(self.cx.global);
        let mut scx = SolveCx {
            pool,
            env: &self.env,
            universe: self.cx.impls.universe,
            impls: Impls::Owned(self.cx.impls),
            decls: &decls,
            body_memo: &mut self.memo,
            global: self.cx.global,
        };
        let answer = self.cx.solver.solve(&mut scx, &goal, &mut self.fuel)?;
        match answer {
            Answer::Holds { .. } => Ok(true),
            Answer::Overflow => {
                let message = format!(
                    "the proof that {} implements {} needs more than 64 nested bounds",
                    self.show(self_ty),
                    self.cx.names.display_name(trait_)
                );
                self.report_depth(0, message);
                Ok(true)
            }
            Answer::OutOfFuel => {
                self.too_complex = true;
                self.report(0, Code::ItemTooComplex, TOO_COMPLEX.to_owned());
                Ok(false)
            }
            _ => Ok(false),
        }
    }

    /// A written requirement key may not be `Inspectable` or extend it
    /// (`req.key.inspectable.error`).
    fn check_key(&mut self, key: Ty, slot: u32) {
        let pool = self.pool();
        if crate::body::is_inspectable_key(
            self.cx.lookup,
            pool,
            self.cx.names.known.inspectable,
            key,
        ) {
            let message = format!(
                "{} is `Inspectable` or extends it, so it cannot be a requirement key",
                self.show(key)
            );
            self.report(slot, Code::InspectableRequirement, message);
        }
    }

    /// A written bound on `self_ty`: the types in its arguments and
    /// bindings are written types (`trait.bound.no-implied.positions`),
    /// and its arguments meet its trait's own parameter bounds. Its own
    /// arguments may be left to defaults, so only they are checked.
    fn check_bound(&mut self, self_ty: Ty, b: Ty) -> StageResult<()> {
        let pool = self.pool();
        if let TyData::TraitValue { args, bindings, .. } = pool.get(b) {
            for &a in pool.list_items(args) {
                self.check_ty(a, 0)?;
            }
            for (_, t) in bindings {
                self.check_ty(t, 0)?;
            }
        }
        self.trait_arg_bounds(self_ty, b, 0)
    }

    /// A written trait reference `Tr[A..]` with `Self` as `self_ty`: each
    /// argument meets the bounds `Tr` declares on its parameter
    /// (`trait.bound.unsatisfied`), as a type constructor's arguments do.
    /// The one check every trait reference asks: an implementation's
    /// header, a bound, a supertrait, and a trait value type, whose `Self`
    /// is itself. One goal per declared bound.
    fn trait_arg_bounds(&mut self, self_ty: Ty, b: Ty, slot: u32) -> StageResult<()> {
        let pool = self.pool();
        let TyData::TraitValue { def, args, .. } = pool.get(b) else {
            return Ok(());
        };
        let Some(target) = self.cx.lookup.item(def) else {
            return Ok(());
        };
        let args = pool.list_items(args);
        let goals = crate::written_bounds::goals(pool, def, &target.generics, Some(self_ty), args);
        self.arg_bounds(goals, slot)
    }

    /// Written types against their declared bounds (`trait.bound.no-implied`).
    /// The walk keeps its own stack, in the order a recursive walk would
    /// take, so a type nested 20,000 deep checks. A closed type whose
    /// walk reported nothing is remembered across the module's items
    /// (`clean`): no environment changes its answer, so each alias of a
    /// chain checks its own right-hand side, not the whole expansion.
    ///
    /// A written type deeper than `hd_base::limits::TYPE_DEPTH` is
    /// `type-too-large` (`types.limit.type-size.error`), once per item,
    /// and is not walked: the type walks stop at that depth. Its depth
    /// is one read of its meta word.
    fn check_ty(&mut self, t: Ty, slot: u32) -> StageResult<()> {
        let pool = self.pool();
        if pool.depth(t) > hd_base::limits::TYPE_DEPTH {
            if !self.too_deep {
                self.too_deep = true;
                self.report(slot, Code::TypeTooLarge, TYPE_TOO_LARGE.to_owned());
            }
            return Ok(());
        }
        // `types.limit.references.error`, under the same once per item.
        if self.slots.over(pool, t) {
            if !self.too_deep {
                self.too_deep = true;
                let message = crate::body::TOO_MANY_REFERENCES.to_owned();
                self.report(slot, Code::TypeTooLarge, message);
            }
            return Ok(());
        }
        let mut work = vec![Work::Ty(t, slot)];
        let mut kids: Vec<Work> = Vec::new();
        // A part the pool shares, as `(A[S], A[S])` through a chain of
        // aliases, is checked once per slot: its rules and its parts give
        // the same findings at each of its paths (#1984).
        let mut seen: hd_base::HashSet<(Ty, u32, bool)> = hd_base::HashSet::default();
        while let Some(w) = work.pop() {
            let (t, slot) = match w {
                Work::Clean(t, env, mark) => {
                    if self.out.len() == mark && !self.too_complex {
                        self.clean.insert((t, env));
                    }
                    continue;
                }
                Work::Key(k, slot) => {
                    if !seen.insert((k, slot, true)) {
                        continue;
                    }
                    self.check_key(k, slot);
                    (k, slot)
                }
                Work::Ty(t, slot) => {
                    if !seen.insert((t, slot, false)) {
                        continue;
                    }
                    (t, slot)
                }
            };
            let closed = !(pool.has_param(t)
                || pool.has_infer(t)
                || pool.has_assoc(t)
                || pool.has_opaque(t));
            let env = if closed {
                Some(EnvKey::EMPTY)
            } else {
                Some(self.env.renew_key(self.cx.global))
            };
            if let Some(env) = env {
                if self.clean.contains(&(t, env)) {
                    continue;
                }
                work.push(Work::Clean(t, env, self.out.len()));
            }
            crate::work::header_type();
            self.check_ty_node(t, slot, &mut kids)?;
            work.extend(kids.drain(..).rev());
        }
        Ok(())
    }

    /// Written type arguments meet their parameters' declared bounds and
    /// the bounds' bindings, `goals` in [`crate::written_bounds::goals`]
    /// form (`trait.bound.unsatisfied`, `trait.bound.no-implied.positions`):
    /// one `unsatisfied-trait-bound` at `slot` per argument that misses.
    fn arg_bounds(&mut self, goals: Vec<(usize, Ty, TraitRef, Ty)>, slot: u32) -> StageResult<()> {
        let pool = self.pool();
        let mut missed = None;
        for (i, a, tref, bound) in goals {
            if missed == Some(i) {
                continue;
            }
            if !self.fails_ref(tref, slot)? {
                // The bound's bindings hold too
                // (`trait.bound.no-implied.positions`).
                if let Some((assoc, got, want)) = self.binding_misses(a, bound)?.into_iter().next()
                {
                    let message = format!(
                        "{} does not satisfy {} in `{}`: its `{}` is {}, not {}",
                        self.show(a),
                        self.cx.names.display_name(tref.trait_),
                        self.cx.names.display_name(self.item),
                        self.cx.names.display_name(assoc),
                        self.show(got),
                        self.show(want)
                    );
                    self.report(slot, Code::UnsatisfiedTraitBound, message);
                    missed = Some(i);
                }
                continue;
            }
            let b = pool.intern_ty(&TyData::TraitValue {
                def: tref.trait_,
                args: tref.args,
                bindings: vec![],
            });
            let mut message = format!(
                "{} does not implement {} in `{}`",
                self.show(a),
                self.show(b),
                self.cx.names.display_name(self.item)
            );
            let cx = self.cx;
            message.push_str(crate::written_bounds::float_order_note(
                pool,
                cx.names.known.ord,
                a,
                b,
            ));
            for (name, field) in
                crate::marker_part::fields(&cx.names, cx.lookup, self.pool(), tref.trait_, a)
            {
                let goal = TraitRef {
                    trait_: tref.trait_,
                    self_ty: field,
                    args: hd_types::TyList::EMPTY,
                };
                if self.fails_ref(goal, slot)? {
                    let shown = self.show(field);
                    message.push_str(&crate::marker_part::note(
                        &cx.names,
                        tref.trait_,
                        &name,
                        &shown,
                    ));
                    break;
                }
            }
            self.report(slot, Code::UnsatisfiedTraitBound, message);
            missed = Some(i);
        }
        Ok(())
    }

    /// One type of [`Self::check_ty`]'s walk: its own rules, and its
    /// parts appended to `kids` in the order they are checked.
    fn check_ty_node(&mut self, t: Ty, slot: u32, kids: &mut Vec<Work>) -> StageResult<()> {
        let pool = self.pool();
        if !self.too_complex {
            match self.cycles.check(pool, self.cx.lookup, Impls::Owned(self.cx.impls), self.cx.global, t, &mut self.fuel) {
                Ok(Some(crate::value::Unsized::Cycle)) => self.report(slot, Code::RecursiveValueType,
                    "this instance contains itself by value through an associated payload; use a counted reference (`*`) to break the cycle".to_owned()),
                Ok(Some(crate::value::Unsized::TooDeep(head))) => {
                    let message = crate::value::projection_too_deep(&self.show(head));
                    self.report_depth(slot, message);
                }
                Err(()) => {
                    self.too_complex = true;
                    self.report(0, Code::ItemTooComplex, TOO_COMPLEX.to_owned());
                }
                Ok(None) => {}
            }
        }
        let keys = |row: RowId, kids: &mut Vec<Work>| {
            kids.extend(
                pool.row_data(row)
                    .keys
                    .into_iter()
                    .map(|k| Work::Key(k, slot)),
            );
        };
        match pool.get(t) {
            TyData::Adt(def, args) => {
                let args_v = pool.list_items(args);
                if let Some(def) = def.get()
                    && let Some(target) = self.cx.lookup.item(def)
                {
                    let goals =
                        crate::written_bounds::goals(pool, def, &target.generics, None, args_v);
                    self.arg_bounds(goals, slot)?;
                }
                kids.extend(args_v.iter().map(|&a| Work::Ty(a, slot)));
            }
            TyData::TraitValue { def, args, .. } => {
                // A trait value type or requirement key keeps only the
                // arguments written or filled from defaults; a default that
                // names `Self` cannot fill (`trait.dyn.generic-trait`).
                let have = pool.list_items(args).len();
                let want = self.cx.lookup.item(def).map_or(0, |t| t.generics.len());
                if have < want {
                    let message = format!(
                        "`{}` is written without all of its generic arguments",
                        self.cx.names.display_name(def)
                    );
                    self.report(slot, Code::PartialGenericArguments, message);
                }
                self.trait_arg_bounds(t, t, slot)?;
                if let TyData::TraitValue { args, bindings, .. } = pool.get(t) {
                    kids.extend(pool.list_items(args).iter().map(|&a| Work::Ty(a, 0)));
                    kids.extend(bindings.iter().map(|&(_, b)| Work::Ty(b, 0)));
                }
            }
            TyData::Ref { inner: i, .. } => kids.push(Work::Ty(i, slot)),

            TyData::Fn {
                params,
                result,
                row,
                ..
            } => {
                kids.extend(pool.list_items(params).iter().map(|&e| Work::Ty(e, slot)));
                kids.push(Work::Ty(result, slot));
                keys(row, kids);
            }
            TyData::Row(row) | TyData::Context(row) => keys(row, kids),
            // An opaque type's captured arguments and its bound, and a
            // projection's parts, are written types too.
            TyData::Opaque { args, bound, .. } => {
                kids.extend(pool.list_items(args).iter().map(|&a| Work::Ty(a, slot)));
                kids.push(Work::Ty(bound, slot));
            }
            // A closure's type is never written; its signature is checked
            // where the closure is.
            TyData::Closure { sig, .. } => kids.push(Work::Ty(sig, slot)),
            TyData::Assoc { self_ty, args, .. } => {
                kids.push(Work::Ty(self_ty, slot));
                kids.extend(pool.list_items(args).iter().map(|&a| Work::Ty(a, slot)));
            }
            // No part and no bound to check.
            TyData::Param(_)
            | TyData::Prim(_)
            | TyData::Never
            | TyData::Poison
            | TyData::Const(_)
            | TyData::Infer(_)
            | TyData::Canon(_) => {}
        }
        Ok(())
    }

    /// The value rule of a declaration: a struct, enum or newtype that
    /// holds itself through its value fields, payloads or base type
    /// (`data.struct.no-recursion`, `data.enum.no-recursion`,
    /// `types.newtype.no-recursion`), reported once, at the first such
    /// position, with a fix-it that writes `*` before every one
    /// (`data.struct.no-recursion.fix`, `data.enum.no-recursion.fix`,
    /// `types.newtype.no-recursion.fix`).
    fn value_item(&mut self, it: &Item) {
        let Some(fields) = crate::value::value_fields(&it.data) else {
            return;
        };
        let (pool, lookup, global) = (self.pool(), self.cx.lookup, self.cx.global);
        let def = it.def;
        let Some((holding, group)) = self.values.decided(global, pool, lookup, def, |d| {
            let me = d.get(def).filter(|me| me.cyclic)?;
            let head = me.group.first().copied()?;
            let holding: Vec<usize> = fields
                .iter()
                .enumerate()
                .filter(|&(_, &t)| d.holds_group(pool, t, head))
                .map(|(i, _)| i)
                .collect();
            Some((holding, me.group.clone()))
        }) else {
            return;
        };
        let Some(&first) = holding.first() else {
            return;
        };
        let names = &self.cx.names;
        let key = |d: DefId| {
            (
                names.module_of(d),
                names.display_name(d).to_owned(),
                d.raw(),
            )
        };
        if self.values.reporter(lookup, &group, key) != Some(def) || self.embeds_itself(def) {
            return;
        }
        let name = names.display_name(it.def);
        let field = |f: &hd_iface::Field| names.text(f.name);
        let through = match &it.data {
            ItemData::Struct(fs, _) => format!(
                "the struct `{name}` holds itself through the field `{}`",
                field(&fs[first])
            ),
            ItemData::Enum {
                shared, variants, ..
            } => format!(
                "the enum `{name}` holds itself through the payload field `{}`",
                shared
                    .iter()
                    .chain(variants.iter().flat_map(|v| &v.fields))
                    .nth(first)
                    .map_or("", field)
            ),
            _ => format!("the newtype `{name}` holds itself through its base type"),
        };
        let message = format!(
            "{through}; a value cannot contain itself, so hold it through a counted reference (`*`), an optional reference, or a collection"
        );
        let slot = |i: usize| u32::try_from(i + 1).unwrap_or(0);
        self.out.push(Finding {
            item: self.item,
            slot: slot(first),
            code: Code::RecursiveValueType,
            message,
            ref_fix: holding.into_iter().map(slot).collect(),
            visibility_fix: Vec::new(),
        });
    }

    /// Whether the struct `def` embeds itself through embedded fields
    /// alone: that cycle is `embedding-cycle` (`data.embed.depth.self`),
    /// reported in place of `recursive-value-type`.
    fn embeds_itself(&self, def: DefId) -> bool {
        let pool = self.pool();
        let lookup = self.cx.lookup;
        let mut seen = hd_base::HashSet::default();
        let mut stack = vec![def];
        while let Some(d) = stack.pop() {
            let Some(ItemData::Struct(fs, _)) = lookup.item(d).map(|i| &i.data) else {
                continue;
            };
            for f in fs.iter().filter(|f| f.embedded) {
                if let Some((e, _)) = pool.adt(f.ty) {
                    if e == def {
                        return true;
                    }
                    if seen.insert(e) {
                        stack.push(e);
                    }
                }
            }
        }
        false
    }

    /// A delegation target: the embedded field `by` implements the trait,
    /// and no method of the trait takes a counted receiver, which no
    /// written expansion forwards (`trait.by.counted-receiver`).
    fn delegation(&mut self, it: &Item, (tr, tv): (DefId, Ty), by: Symbol) -> StageResult<()> {
        let ItemData::Impl { self_ty, .. } = &it.data else {
            return Ok(());
        };
        let self_ty = *self_ty;
        let pool = self.pool();
        let lookup = self.cx.lookup;
        let counted = match lookup.item(tr).map(|i| &i.data) {
            Some(ItemData::Trait(td)) => td.methods.iter().find_map(|&(name, m)| {
                let sig = lookup.item(m)?.sig()?;
                let &(_, rt) = sig.params.first()?;
                match pool.get(rt) {
                    TyData::Ref {
                        counted: true,
                        mutable,
                        ..
                    } if sig.receiver => Some((name, mutable)),
                    _ => None,
                }
            }),
            _ => None,
        };
        if let Some((name, mutable)) = counted {
            let message = format!(
                "{} cannot be delegated: its method `{}` takes `{}self`, which a forwarding method cannot pass to the field",
                self.show(tv),
                self.cx.names.text(name),
                if mutable { "*mut " } else { "*" }
            );
            self.report(0, Code::InvalidDelegation, message);
        }
        let Some((def, args)) = pool.adt(self_ty) else {
            return Ok(());
        };
        let Some(ItemData::Struct(fields, _)) = lookup.item(def).map(|i| &i.data) else {
            return Ok(());
        };
        let args = pool.list_items(args);
        let Some(f) = fields.iter().find(|f| f.embedded && f.name == by) else {
            let message = format!(
                "`{}` has no embedded field `{}`",
                self.show(self_ty),
                self.cx.names.text(by)
            );
            self.report(0, Code::InvalidDelegation, message);
            return Ok(());
        };
        let ft = pool.subst_owner(f.ty, def, args);
        if self.fails(ft, tv, 0)? {
            let message = format!(
                "the field `{}` does not implement {}",
                self.cx.names.text(by),
                self.show(tv)
            );
            self.report(0, Code::InvalidDelegation, message);
        } else if self.field_escapes(it, (def, args, f, ft), tv)? {
            let message = format!(
                "the delegated field `{}` does not satisfy the lifetime required by {}",
                self.cx.names.text(by),
                self.show(tv)
            );
            self.report(0, Code::LocalReferenceEscapes, message);
        }
        Ok(())
    }

    /// Whether the delegated field `f` of struct `def`, `ft` in the impl's
    /// target `def[args]`, implements `tv` only by a `'static` requirement
    /// a written lifetime of the impl does not meet (`trait.by.part-impl`,
    /// `ref.generic.static.impl`): a struct parameter's slot writes the
    /// target's lifetime there, a struct lifetime the target's argument for
    /// it (its last slots, `ref.lifetime.struct.impl.elided`), and a trait
    /// argument's the impl's.
    ///
    /// Cost: one goal, answered from the memo, and one walk of its proof.
    fn field_escapes(
        &mut self,
        it: &Item,
        (def, args, f, ft): (DefId, &[Ty], &hd_iface::Field, Ty),
        tv: Ty,
    ) -> StageResult<bool> {
        let pool = self.pool();
        let (
            ItemData::Impl {
                self_lifetimes,
                trait_slots,
                ..
            },
            Some((trait_, targs)),
        ) = (&it.data, pool.trait_value(tv))
        else {
            return Ok(false);
        };
        let tref = TraitRef {
            trait_,
            self_ty: ft,
            args: targs,
        };
        let Answer::Holds { obligations, .. } = self.answer_ref(tref, 0)? else {
            return Ok(false);
        };
        if obligations.is_empty() {
            return Ok(false);
        }
        let starts: Vec<usize> = (args.iter())
            .scan(0, |at, &t| {
                Some(std::mem::replace(at, *at + pool.ref_slots(t)))
            })
            .collect();
        let at = |list: &[u16], k: usize| list.get(k).map_or(0, |&l| u32::from(l));
        let written = |w: Written| match w {
            Written::Param(p, s) if p.owner == def => starts
                .get(usize::from(p.index))
                .map_or(0, |&from| at(self_lifetimes, from + s)),
            Written::Declared(k) => at(trait_slots, k),
            Written::Param(..) => 0,
        };
        let lifetimes = (self.cx.lookup.item(def).map(|i| &i.generics))
            .map_or(0, |gs| gs.iter().filter(|g| g.lifetime).count());
        let first = self_lifetimes.len().saturating_sub(lifetimes);
        let subject: Vec<u16> = (f.lifetimes.iter())
            .map(|&j| match j {
                0 => 0,
                j => self_lifetimes
                    .get(first + usize::from(j) - 1)
                    .copied()
                    .unwrap_or(0),
            })
            .collect();
        let goal = (goal_tuple(pool, f.ty, targs), goal_tuple(pool, ft, targs));
        let tables = (
            self.cx.lookup,
            Impls::Owned(self.cx.impls),
            self.cx.names.known.suspend,
        );
        written_escapes(tables, pool, &obligations, goal, (&subject, &written))
    }
}

fn sig_tys(sig: &FnSig) -> Vec<Ty> {
    sig.params.iter().map(|p| p.1).chain([sig.ret]).collect()
}

/// What a trait value a host method returns is
/// (`module.boundary.not-safe.error`): the program's own trait, whose
/// methods cross the boundary as a host handle's; a std host handle
/// trait, whose methods the host ABI fixes; or neither.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Returned {
    Program,
    StdHandle,
    NotHandle,
}

/// Why a type in a host signature cannot cross there.
enum Fault {
    /// A type with a field that is not `pub` and without the trait its
    /// direction needs (`module.boundary.error`).
    Private,
    /// A type `module.boundary.not-safe` excludes, and why
    /// (`module.boundary.not-safe.error`).
    NotSafe(&'static str),
}

/// A host capability trait (`module.profile.definition`,
/// `module.host.package.marker`): each method's arguments cross out of hd
/// and its result crosses in (`module.boundary.direction`), and so do
/// those of every program trait whose values a method returns as host
/// handles, and of their supertraits. A signature with a type that would
/// cross without the trait its direction needs (`module.boundary.error`),
/// or that is not boundary-safe (`module.boundary.not-safe.error`), is an
/// error there, once per signature. A runtime profile's host trait and a
/// host handle trait that declare type parameters are errors at that list
/// (`module.host.package.not-generic`); the `@host` marker check reports a
/// package's own. `roots` are the host traits, each marked when it is a
/// package's; `returned` says what a trait value its methods return is, for
/// a package's host or not.
///
/// Cost: each trait the walk reaches once, and each signature's distinct
/// types once per signature.
///
/// A package host trait whose library `c.library` names has a C
/// provider: its methods are held to the C value table instead
/// ([`c_fault`], `module.host.package.c-types`), and so are the handle
/// traits it returns, which share its library ([`CLibraries`]). The
/// sequences their methods' parameters lend go to `spans`
/// (`FnSig::spans`), as do those a package host method lends its
/// provider of another kind (`module.host.package.native-references`).
pub fn boundary(
    cx: &HeaderCx<'_>,
    roots: &[(DefId, bool)],
    returned: &dyn Fn(DefId, bool) -> Returned,
    c: &CLibraries<'_>,
    spans: &mut Vec<Inferred>,
) -> StageResult<Vec<Finding>> {
    let mut out = Vec::new();
    // Each C-bound root with its library, asked once.
    let mut c_roots = Vec::new();
    let mut plain = Vec::new();
    for &(def, package) in roots {
        match (c.library)(def) {
            Some(library) => c_roots.push((def, package, library)),
            None => plain.push((def, package)),
        }
    }
    let roots: &[(DefId, bool)] = &plain;
    let serialize = cx.names.known.serialize;
    let deserialize = cx.names.known.deserialize;
    let mut traits = roots.to_vec();
    let mut queued: hd_base::HashSet<DefId> = roots.iter().map(|r| r.0).collect();
    // The traits a host binds a provider or a handle for, each once.
    let generic = |def: DefId, what: &str, out: &mut Vec<Finding>| {
        if cx.lookup.item(def).is_some_and(|i| !i.generics.is_empty()) {
            out.push(Finding::new(
                def,
                1,
                Code::BoundaryNotSafe,
                format!("a {what} trait declares no type parameters"),
            ));
        }
    };
    // `module.host.package.no-assoc` and `module.host.package.one-instance`:
    // the host binds one provider object, whose members are the trait's
    // methods and its supertraits', by name. An associated type would need
    // a binding per row key, and one trait at two argument lists two
    // members of one name. Reported at the trait's header.
    //
    // Cost: one visit per distinct supertrait of `def`, over a worklist.
    let shape = |def: DefId, what: &str, out: &mut Vec<Finding>| {
        let pool = cx.names.pool.types();
        let self_ty = pool.intern_ty(&TyData::Param(ParamRef {
            owner: def,
            index: 0,
        }));
        let mut todo = vec![(def, TyList::EMPTY)];
        let mut seen: hd_base::HashMap<DefId, TyList> = hd_base::HashMap::default();
        while let Some((d, args)) = todo.pop() {
            if let Some(&earlier) = seen.get(&d) {
                if earlier != args {
                    out.push(Finding::new(def, 0, Code::BoundaryNotSafe, format!(
                            "a {what} trait reaches each trait at one argument list at most, but this one reaches `{}` at two",
                            cx.names.display_name(d)
                        )));
                    return;
                }
                continue;
            }
            seen.insert(d, args);
            let Some(ItemData::Trait(t)) = cx.lookup.item(d).map(|i| &i.data) else {
                continue;
            };
            if !t.assoc.is_empty() {
                let message = if d == def {
                    format!("a {what} trait declares no associated types")
                } else {
                    format!(
                        "a {what} trait declares no associated types, and its supertrait `{}` declares one",
                        cx.names.display_name(d)
                    )
                };
                out.push(Finding::new(def, 0, Code::BoundaryNotSafe, message));
                return;
            }
            let known = pool.list_items(args);
            for sup in &t.supers {
                let TyData::TraitValue {
                    def: sd, args: sa, ..
                } = pool.get(*sup)
                else {
                    continue;
                };
                // The supertrait's arguments over the root's `Self`, as
                // `body::supertrait_args` fills them.
                let filled: Vec<Ty> = pool
                    .list_items(sa)
                    .iter()
                    .map(|a| pool.subst_trait_params(*a, d, Some(self_ty), known))
                    .collect();
                todo.push((sd, pool.list(&filled)));
            }
        }
    };
    for &(def, package) in roots {
        if !package {
            generic(def, "host capability", &mut out);
        }
        shape(def, "host capability", &mut out);
    }
    // A C-bound root, then each handle trait a checked method returns
    // (`module.host.package.c-handles`), each checked once, with the
    // library it shares with the trait that returns it.
    let mut c_library: hd_base::HashMap<DefId, String> =
        c_roots.iter().map(|r| (r.0, r.2.clone())).collect();
    // The trait each library's entry name is taken by in this walk.
    let short = |def: DefId| {
        let path = cx.names.path(def);
        path.rsplit(['.', '/']).next().unwrap_or("").to_owned()
    };
    // A trait's package-relative path, as its `[host]` entry writes it.
    let relative = |def: DefId| {
        let path = cx.names.path(def);
        path.split_once('/')
            .map_or(path.as_str(), |(_, rest)| rest)
            .replace('/', ".")
    };
    let mut c_entries: hd_base::HashMap<(String, String), DefId> = c_library
        .iter()
        .map(|(&d, library)| ((library.clone(), short(d)), d))
        .collect();
    // Each entry: a trait, for a root whether its package's marker
    // check, not this one, reports a type parameter list, and its library.
    let mut c_todo: Vec<(DefId, Option<bool>, String)> = c_roots
        .into_iter()
        .map(|(d, p, l)| (d, Some(p), l))
        .collect();
    while let Some((def, root, library)) = c_todo.pop() {
        let what = if root.is_some() {
            "host capability"
        } else {
            "host handle"
        };
        if root != Some(true) {
            generic(def, what, &mut out);
        }
        shape(def, what, &mut out);
        for (handle, method) in c_trait(cx, def, &mut out, spans)? {
            let report = |out: &mut Vec<Finding>, message: String| {
                out.push(Finding::new(method, 0, Code::BoundaryNotSafe, message));
            };
            // `cli.host.c.handle-library`: one library serves a handle trait.
            if let Some(other) = c_library.get(&handle) {
                if *other != library {
                    report(
                        &mut out,
                        format!(
                            "the handle trait `{}` is returned by C providers of two libraries, `{other}` and `{library}`; a returned handle's table comes from the one library of the traits that return it",
                            relative(handle)
                        ),
                    );
                }
                continue;
            }
            // `cli.host.c.handle-entry`: one entry symbol names one trait.
            let name = short(handle);
            let entry = format!("{library}_{name}");
            let taken = c_entries
                .get(&(library.clone(), name.clone()))
                .map(|&d| relative(d))
                .or_else(|| (c.root_named)(method, &library, &name));
            if let Some(taken) = taken {
                report(
                    &mut out,
                    format!(
                        "the handle trait `{}` would export the entry symbol `{entry}`, which `{taken}` exports from library `{library}`; rename one of the traits",
                        relative(handle)
                    ),
                );
            }
            c_entries.insert((library.clone(), name), handle);
            c_library.insert(handle, library.clone());
            c_todo.push((handle, None, library.clone()));
        }
    }
    let mut bound = queued.clone();
    let mut next = 0;
    while let Some(&(def, package)) = traits.get(next) {
        next += 1;
        let returned = |d| returned(d, package);
        let Some(ItemData::Trait(t)) = cx.lookup.item(def).map(|i| &i.data) else {
            continue;
        };
        for sup in &t.supers {
            if let TyData::TraitValue { def, .. } = cx.names.pool.types().get(*sup)
                && queued.insert(def)
            {
                traits.push((def, package));
            }
        }
        let lends = (c.package_host)(def);
        for &(_, m) in &t.methods {
            let Some(mi) = cx.lookup.item(m) else {
                continue;
            };
            let Some(sig) = mi.sig() else {
                continue;
            };
            let mut found = Vec::new();
            let mut hc = ItemCheck::new(cx, mi, &mut out);
            // Each parameter with its index in `sig.params`, as
            // `Crossing::param` counts it; the result has none.
            let crossing: Vec<(Ty, Option<u16>)> = (0u16..)
                .zip(&sig.params)
                .skip(usize::from(sig.receiver))
                .map(|(k, p)| (p.1, Some(k)))
                .chain([(sig.ret, None)])
                .collect();
            // The sequences the lent parameters lend, recorded in the
            // method's signature as a C-bound method's are.
            let mut lent = Vec::new();
            for (t, param) in crossing {
                let way_out = param.is_some();
                let tr = if way_out { serialize } else { deserialize };
                // A package host method lends its provider a local
                // reference to a number, to a list of numbers or to an
                // `AsSpan` of numbers, as a C provider is lent one
                // (`module.host.package.native-references`); a suspending
                // call outlives the frame, so it is lent none.
                let lent_as = match param {
                    Some(k) if lends => Some((k, lent_param(&mut hc, t)?)),
                    _ => None,
                };
                if let Some((k, how)) = lent_as
                    && !matches!(how, Lent::No)
                {
                    if !sig.suspends {
                        if let Lent::Span(elem) = how {
                            lent.push((k, elem));
                        }
                        continue;
                    }
                    let message = format!(
                        "{} cannot cross out of hd here: a suspending host method is lent no reference, since its call outlives the caller's frame",
                        hc.show(t)
                    );
                    hc.report(0, Code::BoundaryNotSafe, message);
                    break;
                }
                let mut handles = Vec::new();
                let fault = hc.crossing_fault(t, tr, way_out, &returned, &mut handles)?;
                for h in handles {
                    if bound.insert(h) {
                        found.push(h);
                    }
                    if queued.insert(h) {
                        traits.push((h, package));
                    }
                }
                let Some((bad, fault)) = fault else {
                    continue;
                };
                let way = if way_out { "out of" } else { "into" };
                match fault {
                    Fault::Private => {
                        let message = format!(
                            "{} has a private field and does not implement {}, so it cannot cross {way} hd here",
                            hc.show(bad),
                            cx.names.display_name(tr)
                        );
                        hc.report(0, Code::BoundaryPrivateField, message);
                    }
                    Fault::NotSafe(why) => {
                        let message = format!("{} cannot cross {way} hd here: {why}", hc.show(bad));
                        hc.report(0, Code::BoundaryNotSafe, message);
                    }
                }
                break;
            }
            for h in found {
                generic(h, "host handle", &mut out);
                shape(h, "host handle", &mut out);
            }
            if !lent.is_empty() {
                spans.push(Inferred {
                    def: m,
                    ret: None,
                    row: None,
                    spans: lent,
                });
            }
        }
    }
    Ok(out)
}

/// Whether parameter type `t` is a local reference a package host method
/// may lend its provider (`module.host.package.native-references`): a
/// row of the C value table that is a reference, to a number, to a list
/// of numbers or to an `AsSpan` of numbers.
///
/// Cost: at most one `AsSpan` proof, then a constant number of pool reads.
fn lent_param(hc: &mut ItemCheck<'_, '_>, t: Ty) -> StageResult<Lent> {
    use hd_host_abi::c::Param;
    if !matches!(hc.pool().get(t), TyData::Ref { counted: false, .. }) {
        return Ok(Lent::No);
    }
    let span = hc.span_elem(t)?;
    let lent = matches!(
        c_param(&hc.cx.names, t, false, span),
        Ok(Param::Ref { .. } | Param::List { .. })
    );
    Ok(match (lent, span) {
        (false, _) => Lent::No,
        (true, None) => Lent::Plain,
        (true, Some(elem)) => Lent::Span(elem),
    })
}

/// Whether a parameter is lent ([`lent_param`]).
enum Lent {
    /// It is not a reference a provider may be lent.
    No,
    /// A reference to a number.
    Plain,
    /// A reference to a sequence of `elem` it lends through `AsSpan`.
    Span(Ty),
}

/// What the boundary check knows of a package's host traits from its
/// manifest: which traits are `@host` ones, and of its C providers
/// (`cli.host.c.file`), the library of a C-bound root trait and which root
/// trait of the package of a definition takes an entry name in a library.
pub struct CLibraries<'a> {
    /// Whether a trait is a package's `@host` trait, whose methods may lend
    /// their provider a local reference
    /// (`module.host.package.native-references`).
    pub package_host: &'a dyn Fn(DefId) -> bool,
    /// The `c` library of a root trait's `[host]` entry, when it has one.
    pub library: &'a dyn Fn(DefId) -> Option<String>,
    /// The path of a C-bound root trait of `near`'s package whose entry
    /// symbol in `library` is `library_NAME`, when there is one.
    pub root_named: &'a dyn Fn(DefId, &str, &str) -> Option<String>,
}

/// Where a type stands in a C-bound method's signature.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CPlace {
    /// A parameter of a method that returns at once.
    Param,
    /// A parameter of a suspending method (`module.host.package.c-suspend`).
    SuspendParam,
    /// The result of a method that returns at once.
    Result,
    /// The result of a suspending method, completed through its token.
    SuspendResult,
}

/// The C value table check of the package host trait `def`, which its
/// package's `[host]` table binds to a C provider
/// (`module.host.package.c-types`, `c-references`, `c-suspend`): the
/// first type of each method's signature outside the table is an error
/// there, once per signature. Its table holds its own methods in source
/// order, so a supertrait, whose methods have no place in it, is an error
/// at the trait.
///
/// Cost: each method once, and each signature type once; no type is
/// walked deeper than a reference to a list of numbers.
fn c_trait(
    cx: &HeaderCx<'_>,
    def: DefId,
    out: &mut Vec<Finding>,
    spans: &mut Vec<Inferred>,
) -> StageResult<Vec<(DefId, DefId)>> {
    let mut handles = Vec::new();
    // ruled out: a C-bound root is a package `@host` trait (the driver's
    // `host_boundaries` keeps trait items), and a handle is the trait of
    // a returned trait value ([`c_handle`]).
    let Some(ItemData::Trait(t)) = cx.lookup.item(def).map(|i| &i.data) else {
        return Err(hd_base::NotImplemented::bug(
            hd_base::Stage::HeaderCheck,
            "a C-bound trait that is no trait item",
        ));
    };
    if !t.supers.is_empty() {
        out.push(Finding::new(def, 0, Code::BoundaryNotSafe, "a trait bound to a C provider has no supertraits: its function table holds its own methods, in source order".to_owned()));
    }
    for &(_, m) in &t.methods {
        // ruled out: a trait's methods are its own method items, each
        // with a signature.
        let Some(sig) = cx.lookup.item(m).and_then(Item::sig) else {
            return Err(hd_base::NotImplemented::bug(
                hd_base::Stage::HeaderCheck,
                "a trait method with no signature",
            ));
        };
        if !sig.suspends
            && let Some(handle) = c_handle(&cx.names, sig.ret)
        {
            handles.push((handle, m));
        }
        let (param, result) = if sig.suspends {
            (CPlace::SuspendParam, CPlace::SuspendResult)
        } else {
            (CPlace::Param, CPlace::Result)
        };
        // The sequences the parameters lend, resolved once here and
        // recorded in the method's signature for the C table.
        let mut lent = Vec::new();
        if let Some(mi) = cx.lookup.item(m) {
            let mut hc = ItemCheck::new(cx, mi, out);
            // Indexed by `u16`, as `Crossing::param` is.
            for (k, p) in (0u16..).zip(&sig.params) {
                if let Some(elem) = hc.span_elem(p.1)? {
                    lent.push((k, elem));
                }
            }
        }
        let span = |k: usize| (lent.iter().find(|(p, _)| usize::from(*p) == k)).map(|&(_, e)| e);
        let fault = (sig.params.iter().enumerate())
            .skip(usize::from(sig.receiver))
            .map(|(k, p)| (p.1, param, span(k)))
            .chain([(sig.ret, result, None)])
            .find_map(|(t, place, span)| c_fault(cx, t, place, span).map(|why| (t, place, why)));
        if !lent.is_empty() {
            spans.push(Inferred {
                def: m,
                ret: None,
                row: None,
                spans: lent,
            });
        }
        if let Some((t, place, why)) = fault {
            let way = if matches!(place, CPlace::Result | CPlace::SuspendResult) {
                "from"
            } else {
                "to"
            };
            out.push(Finding::new(
                m,
                0,
                Code::BoundaryNotSafe,
                format!(
                    "{} cannot cross {way} a C provider here: {why}",
                    hd_iface::show_ty(&cx.names, t)
                ),
            ));
        }
    }
    Ok(handles)
}

/// The trait of `t` when it is a returned host handle a C provider may
/// return (`module.host.package.c-handles`): a reference to a trait value
/// of a program trait, not std's.
#[must_use]
pub fn c_handle(names: &Names<'_>, t: Ty) -> Option<DefId> {
    let pool = names.pool.types();
    let TyData::Ref { inner, .. } = pool.get(t) else {
        return None;
    };
    let TyData::TraitValue { def, .. } = pool.get(inner) else {
        return None;
    };
    (!names.path(def).starts_with("std/")).then_some(def)
}

/// Why `t` at `place` is no row of the C value table, or `None` when it
/// is one.
fn c_fault(cx: &HeaderCx<'_>, t: Ty, place: CPlace, span: Option<Ty>) -> Option<&'static str> {
    let suspends = matches!(place, CPlace::SuspendParam | CPlace::SuspendResult);
    match place {
        CPlace::Param | CPlace::SuspendParam => c_param(&cx.names, t, suspends, span).err(),
        CPlace::Result | CPlace::SuspendResult => c_result(&cx.names, t, suspends).err(),
    }
}

/// The number row of `t`, when it is a number type.
fn c_num(pool: Types<'_>, t: Ty) -> Option<hd_host_abi::c::Num> {
    use hd_host_abi::c::Num;
    use hd_types::Prim;
    let TyData::Prim(p) = pool.get(t) else {
        return None;
    };
    Some(match p {
        Prim::I8 => Num::I8,
        Prim::I16 => Num::I16,
        Prim::I32 => Num::I32,
        Prim::I64 => Num::I64,
        Prim::U8 => Num::U8,
        Prim::U16 => Num::U16,
        Prim::U32 => Num::U32,
        Prim::U64 => Num::U64,
        Prim::Usize => Num::Usize,
        Prim::F32 => Num::F32,
        Prim::F64 => Num::F64,
        Prim::Bool | Prim::Char | Prim::String => return None,
    })
}

/// The element of `t` when it is a `List`.
fn c_list_of(names: &Names<'_>, t: Ty) -> Option<Ty> {
    let pool = names.pool.types();
    match pool.get(t) {
        TyData::Adt(AdtId::Declared(def), args) if def == names.known.list => {
            pool.list_items(args).first().copied()
        }
        _ => None,
    }
}

/// The C value table row of parameter type `t` of a method that
/// suspends when `suspends` (`module.host.package.c-types`,
/// `c-references`, `c-suspend`), or why it has none: `bool` and the
/// numbers; for a method that returns at once, also `string` and a local
/// reference to a number or to a list of numbers. `span` is the element
/// of the sequence a reference lends through `AsSpan` (`FnSig::spans`),
/// which the checker resolved.
///
/// Cost: a constant number of pool reads.
pub fn c_param(
    names: &Names<'_>,
    t: Ty,
    suspends: bool,
    span: Option<Ty>,
) -> Result<hd_host_abi::c::Param, &'static str> {
    use hd_host_abi::c::Param;
    let pool = names.pool.types();
    if t == Ty::BOOL {
        return Ok(Param::Bool);
    }
    if let Some(num) = c_num(pool, t) {
        return Ok(Param::Num(num));
    }
    if suspends {
        return Err(
            "a suspending method of a C-bound trait takes only numbers and `bool`, since the instance runs on while C works",
        );
    }
    if t == Ty::STRING {
        return Ok(Param::Str);
    }
    match pool.get(t) {
        TyData::Ref {
            inner,
            counted: false,
            mutable,
        } => {
            if let Some(num) = c_num(pool, inner) {
                Ok(Param::Ref { num, mutable })
            } else if let Some(num) = c_list_of(names, inner)
                .or(span)
                .and_then(|e| c_num(pool, e))
            {
                Ok(Param::List { num, mutable })
            } else {
                Err(
                    "a local reference crosses to C only to a number, or to a list or an `AsSpan` sequence of numbers",
                )
            }
        }
        _ => Err(
            "a C function takes `bool`, numbers, `string`, and local references to numbers and to lists of numbers",
        ),
    }
}

/// The C value table row of result type `t` of a method that suspends
/// when `suspends`, or why it has none: `void`, `bool` or a number; a
/// suspending method's completion is a number, `List[u8]`, or a `Result`
/// of one of them with an `i32` error.
///
/// Cost: a constant number of pool reads.
pub fn c_result(
    names: &Names<'_>,
    t: Ty,
    suspends: bool,
) -> Result<hd_host_abi::c::Ret, &'static str> {
    use hd_host_abi::c::{Num, Ret};
    let pool = names.pool.types();
    if suspends {
        let completed = |t: Ty| {
            if let Some(num) = c_num(pool, t) {
                Some(Ret::Num(num))
            } else {
                (c_list_of(names, t).and_then(|e| c_num(pool, e)) == Some(Num::U8))
                    .then_some(Ret::Bytes)
            }
        };
        return completed(t)
            .or_else(|| match pool.get(t) {
                TyData::Adt(AdtId::Declared(def), args) if def == names.known.result => {
                    match pool.list_items(args) {
                        [value, error] if *error == Ty::I32 => {
                            completed(*value).map(|r| Ret::Result(Box::new(r)))
                        }
                        _ => None,
                    }
                }
                _ => None,
            })
            .ok_or(
                "a C completion is a number, `List[u8]`, or a `Result` of one of them with an `i32` error",
            );
    }
    if t == Ty::VOID {
        return Ok(Ret::Void);
    }
    if t == Ty::BOOL {
        return Ok(Ret::Bool);
    }
    if let Some(num) = c_num(pool, t) {
        return Ok(Ret::Num(num));
    }
    if let Some(handle) = c_handle(names, t) {
        let path = names.path(handle);
        return Ok(Ret::Handle(
            path.rsplit(['.', '/']).next().unwrap_or("").to_owned(),
        ));
    }
    if matches!(pool.get(t), TyData::Ref { inner, .. }
        if matches!(pool.get(inner), TyData::TraitValue { .. }))
    {
        return Err("a C provider returns a handle of a program's own trait, not of std's");
    }
    Err(
        "a C function returns `void`, `bool` or a number; a string or a list comes back from a suspending method's completion",
    )
}

impl ItemCheck<'_, '_> {
    /// The element of the sequence that a `&C` or `&mut C` parameter `t`
    /// lends a C provider when `C` implements `std.rt.AsSpan[T]`
    /// (`module.host.package.c-references`), else `None`.
    fn span_elem(&mut self, t: Ty) -> StageResult<Option<Ty>> {
        let pool = self.pool();
        let TyData::Ref {
            inner,
            counted: false,
            ..
        } = pool.get(t)
        else {
            return Ok(None);
        };
        let as_span = self.cx.names.known.boundary.as_span;
        let impls = Impls::Owned(self.cx.impls);
        let Some(args) = hd_types::solver::self_fixed_args(pool, impls, as_span, inner) else {
            return Ok(None);
        };
        let [elem] = *pool.list_items(args) else {
            return Ok(None);
        };
        let tref = TraitRef {
            trait_: as_span,
            self_ty: inner,
            args,
        };
        Ok((!self.fails_ref(tref, 0)?).then_some(elem))
    }

    /// The types inside `t` when it crosses as a sequence or a map, keyed
    /// on its traits: a sequence implements `std.rt.AsSpan[T]` and, to
    /// enter hd, `FromListLiteral[T]` (`module.boundary.sequence`); a map
    /// implements `FromMapLiteral[K, V]` and, to leave hd, `&C` is
    /// `Iterable[(&K, &V)]` whose cursor is an `ExactSizeIterator`
    /// (`module.boundary.map-traits`). `None` when it implements neither
    /// `AsSpan` nor `FromMapLiteral`; `Err` when it lacks its direction's.
    ///
    /// Cost: one head match per candidate impl and at most three proofs.
    fn collection_parts(
        &mut self,
        t: Ty,
        out: bool,
    ) -> StageResult<Option<Result<Vec<Ty>, &'static str>>> {
        let pool = self.pool();
        let b = self.cx.names.known.boundary;
        let impls = Impls::Owned(self.cx.impls);
        let fixed = |trait_| hd_types::solver::self_fixed_args(pool, impls, trait_, t);
        let tref = |trait_, self_ty, args: &[Ty]| TraitRef {
            trait_,
            self_ty,
            args: pool.list(args),
        };
        if let Some(args) = fixed(b.as_span)
            && let [elem] = *pool.list_items(args)
            && !self.fails_ref(tref(b.as_span, t, &[elem]), 0)?
        {
            if !out && self.fails_ref(tref(b.from_list, t, &[elem]), 0)? {
                return Ok(Some(Err(
                    "it implements `AsSpan` but not `FromListLiteral`, so hd cannot build it from the host's items",
                )));
            }
            return Ok(Some(Ok(vec![elem])));
        }
        let Some(args) = fixed(b.from_map) else {
            return Ok(None);
        };
        let [key, value] = *pool.list_items(args) else {
            return Ok(None);
        };
        if self.fails_ref(tref(b.from_map, t, &[key, value]), 0)? {
            return Ok(None);
        }
        if out {
            let borrowed = |inner| {
                pool.intern_ty(&TyData::Ref {
                    inner,
                    mutable: false,
                    counted: false,
                })
            };
            let item = pool.product(pool.list(&[borrowed(key), borrowed(value)]), None);
            let map = borrowed(t);
            if self.fails_ref(tref(b.iterable, map, &[item]), 0)? {
                return Ok(Some(Err(
                    "it implements `FromMapLiteral[K, V]`, but a reference to it does not implement `Iterable[(&K, &V)]`, so hd cannot read its entries",
                )));
            }
            let cursor = match self.cx.lookup.item(b.iterable).map(|i| &i.data) {
                Some(ItemData::Trait(tr)) => tr.assoc.first().map(|&(_, assoc)| {
                    pool.intern_ty(&TyData::Assoc {
                        assoc,
                        trait_: b.iterable,
                        self_ty: map,
                        args: pool.list(&[item]),
                    })
                }),
                _ => None,
            };
            let cursor = match cursor {
                Some(c) => {
                    self.normalize_here(c, &mut Vec::new(), &mut hd_base::HashMap::default())?
                }
                None => None,
            };
            let exact = match cursor {
                Some(c) => !self.fails_ref(tref(b.exact, c, &[item]), 0)?,
                None => false,
            };
            if !exact {
                return Ok(Some(Err(
                    "the cursor over a reference to it is not an `ExactSizeIterator`, so hd cannot write its entry count first",
                )));
            }
        }
        Ok(Some(Ok(vec![key, value])))
    }

    /// The first type in `t`, crossing out of hd when `out`, that cannot
    /// cross: one that `module.boundary.not-safe` excludes, or one that
    /// has a field that is not `pub` and does not implement `tr`. Such a
    /// type that implements `tr` crosses as its implementation writes or
    /// builds it (`module.boundary.serialize.exact`,
    /// `module.boundary.deserialize.exact`), so its fields do not cross. A
    /// struct whose fields are all `pub` crosses through its fields, an
    /// enum through its payloads (`module.boundary.public`), a newtype
    /// through its base (`data.struct.contains`), a union through its
    /// cases, and the other types that may cross through their contents
    /// (`module.boundary.allowed`). The program traits whose values a
    /// result returns as host handles go to `handles`.
    ///
    /// Cost: one visit per distinct type in `t`, over a worklist, so a
    /// deeply nested type does not deepen the native stack.
    fn crossing_fault(
        &mut self,
        t: Ty,
        tr: DefId,
        out: bool,
        returned: &dyn Fn(DefId) -> Returned,
        handles: &mut Vec<DefId>,
    ) -> StageResult<Option<(Ty, Fault)>> {
        let pool = self.pool();
        let known = self.cx.names.known;
        let whole = t;
        let mut todo = vec![t];
        let mut seen = hd_base::HashSet::default();
        while let Some(t) = todo.pop() {
            if !seen.insert(t) {
                continue;
            }
            let not_safe = |why| Ok(Some((t, Fault::NotSafe(why))));
            let parts: Vec<Ty> = match pool.get(t) {
                TyData::Fn { .. } => return not_safe("a function or closure is not boundary-safe"),
                // `module.boundary.never-result`.
                TyData::Never if out || t != whole => {
                    return not_safe("`never` crosses only as a host method's whole result");
                }
                TyData::Ref { inner, counted, .. } => {
                    let TyData::TraitValue { def, .. } = pool.get(inner) else {
                        // A counted reference crosses as its referent's
                        // tree (`module.boundary.tree`).
                        if counted {
                            todo.push(inner);
                            continue;
                        }
                        return not_safe("a local reference is not boundary-safe");
                    };
                    if out {
                        return not_safe(
                            "no trait value crosses to the host, neither the program's own nor a host handle",
                        );
                    }
                    match returned(def) {
                        Returned::Program => handles.push(def),
                        Returned::StdHandle => {}
                        Returned::NotHandle => {
                            return not_safe(
                                "its trait is not a host handle trait, so it is not boundary-safe",
                            );
                        }
                    }
                    Vec::new()
                }
                // Anonymous products and sums cross through their ordered members.
                TyData::Adt(AdtId::Sum | AdtId::Product { .. }, args) => {
                    pool.list_items(args).to_vec()
                }
                // `module.boundary.rows`: a context bundles requirement
                // bindings, which are no data.
                TyData::Context(_) => {
                    return not_safe(
                        "a provider context bundles requirement bindings, not data, so it is not boundary-safe",
                    );
                }
                TyData::Adt(AdtId::Declared(def), args) => {
                    let type_items = pool.list_items(args);
                    let sub = |x: Ty| pool.subst_owner(x, def, type_items);
                    if def == known.suspend {
                        return not_safe(
                            "a suspension is a live runtime handle, which is not boundary-safe",
                        );
                    }
                    match self.cx.lookup.item(def).map(|i| &i.data) {
                        _ if def == known.list || def == known.map => type_items.to_vec(),
                        Some(ItemData::Struct(..))
                            if let Some(crossing) = self.collection_parts(t, out)? =>
                        {
                            match crossing {
                                Ok(parts) => parts,
                                Err(why) => return not_safe(why),
                            }
                        }
                        Some(ItemData::Struct(fields, _)) => {
                            if fields.iter().any(|f| !f.public && !f.embedded) {
                                let bound = pool.bare_trait(tr);
                                if self.fails(t, bound, 0)? {
                                    return Ok(Some((t, Fault::Private)));
                                }
                                // It crosses as its implementation writes
                                // or builds it, not through its fields.
                                continue;
                            }
                            fields.iter().map(|f| sub(f.ty)).collect()
                        }
                        Some(ItemData::Enum {
                            shared, variants, ..
                        }) => shared
                            .iter()
                            .chain(variants.iter().flat_map(|v| &v.fields))
                            .map(|f| sub(f.ty))
                            .collect(),
                        // A newtype contains its base (`data.struct.contains`).
                        Some(ItemData::Newtype(base, ..)) => vec![sub(*base)],
                        _ => Vec::new(),
                    }
                }
                _ => Vec::new(),
            };
            // In source order: the first part is taken first.
            todo.extend(parts.into_iter().rev());
        }
        Ok(None)
    }
}

/// Rebuilds a type from children already normalized.
struct Settled<'m>(&'m hd_base::HashMap<Ty, Ty>);

impl hd_types::TyMap for Settled<'_> {
    fn ty(&mut self, t: Ty) -> Ty {
        self.0.get(&t).copied().unwrap_or(t)
    }
    fn row(&mut self, r: RowId) -> RowId {
        r
    }
}
