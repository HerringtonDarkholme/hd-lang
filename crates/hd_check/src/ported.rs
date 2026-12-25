//! Bodies a ported check stage gave (#3384, `crates/hd_tir/DESIGN.md`
//! §4.13.1 "The Check Stage Frame"). The stage hands back finished TIR in
//! its wire form, and [`crate::body::check_fn_body`], which every check of
//! a declared function goes through, takes it in place of its own check.
//! What makes a default's value, a generated method or a function's facts
//! asks for its body too ([`Part`]).
//! So a caller, the inference of omitted rows and the module's summaries
//! read a ported body as they read a Rust one.

use hd_base::work::Counter;
use hd_base::{DefId, HashMap, NodeIdx, NotImplemented, Stage, StageResult, Symbol};
use hd_resolve::{ImplKind, ItemData};
use hd_syntax::{NodeRef, SyntaxKind};
use hd_tir::Body;
use hd_tir::ir::{Callee, ChoiceKind, PlaceRoot, Tag, VerifyError};
use hd_types::wire::{Beside, ImplUse};
use hd_types::{Ty, TyData};

use crate::body::BodyCx;
use crate::init::{Global, InitFacts, StmtSummary};
use crate::results::RowFacts;

/// The node of a module's `Init` body: the file's root.
const ROOT: NodeIdx = NodeIdx::from_raw(0);

/// What a body is of its definition (`selfhost/src/check/part.hd`). The
/// order is the frame's: a new one is added at the end.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    /// A function's or a method's, at its declaration's node, or a
    /// forwarding method's, which has none.
    Function,
    /// A default's value, at its expression's node.
    Default,
    /// The message, the cause and the `From` conversion that `@error`
    /// generates, without a node.
    ErrorMessage,
    ErrorCause,
    ErrorFrom,
    /// A derived method's, without a node.
    Derived,
    /// The module's initialization, at the file's root.
    Init,
    /// The facts of a function, at its declaration's node.
    Facts,
}

impl Part {
    const ALL: [Part; 8] = [
        Part::Function,
        Part::Default,
        Part::ErrorMessage,
        Part::ErrorCause,
        Part::ErrorFrom,
        Part::Derived,
        Part::Init,
        Part::Facts,
    ];

    #[must_use]
    pub fn from_u8(v: u8) -> Option<Part> {
        Self::ALL.get(usize::from(v)).copied()
    }
}

/// Which body of a module: a `@cfg` pair shares its definition, and only its
/// node tells the two apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub def: DefId,
    pub part: Part,
    /// [`NodeIdx::NONE`] for a body that the source does not write.
    pub node: NodeIdx,
}

/// The wire forms of the bodies a stage checked in one module.
#[derive(Debug, Default)]
pub struct Ported {
    bodies: HashMap<Key, Given>,
}

/// One body a stage gave: its TIR's wire form, and that of what it has
/// beside it ([`Beside`]).
#[derive(Debug)]
struct Given {
    tir: Vec<u8>,
    beside: Vec<u8>,
}

impl Ported {
    /// Keeps a body; `false` when the stage gave another for `key`.
    #[must_use]
    pub fn add(&mut self, key: Key, tir: Vec<u8>, beside: Vec<u8>) -> bool {
        self.bodies.insert(key, Given { tir, beside }).is_none()
    }
}

/// The body the stage gave for `key`, with what a check of it gives: its
/// result type, the inferred one if its declaration omits it, and its row
/// facts. `None` when the stage declined it, or when a tool collects the
/// check's source facts, which a body's TIR does not hold.
///
/// The stage accepts only a body that reports nothing. A body that does not
/// read back as its definition's is a bug of the stage. Cost: one decode of
/// the body and one pass over it.
pub(crate) fn body(cx: &BodyCx<'_>, key: Key) -> StageResult<Option<(Body, Ty, RowFacts)>> {
    let Some((body, beside)) = read(cx, key)? else {
        return Ok(None);
    };
    let def = key.def;
    // An omitted result is the one the body gave.
    let ret = body
        .value_ty(body.sub_root[0])
        .ok_or_else(|| bug(cx, def, "its body has no root block"))?;
    let facts = facts_of(cx, &body, 0..body.len(), &beside.taken);
    cx.init.borrow_mut().facts.insert(def, facts);
    let facts = RowFacts {
        used: cx.names.pool.row_data(beside.row),
        fuel_left: Some(cx.fuel),
    };
    Ok(Some((body, ret, facts)))
}

/// A stage's stop on `def`: `why`.
fn bug(cx: &BodyCx<'_>, def: DefId, why: &str) -> NotImplemented {
    let path = cx.names.path(def);
    NotImplemented::bug(
        Stage::Body,
        format!("the ported `check` stage failed on `{path}`: {why}"),
    )
}

/// What the instructions `insts` of `body` and the implementations `taken`
/// that its calls take for their callees' bounds may read, write and run
/// (`module.init.definite`, `module.init.cycle.dependency`), as
/// [`crate::ck::Ck`] notes them while it checks: a chosen implementation's
/// methods, and every one of the module where the choice is a bound's or a
/// trait value's. Cost: one pass over the instructions, and one visit of
/// each method of the implementations taken.
fn facts_of(
    cx: &BodyCx<'_>,
    body: &Body,
    insts: std::ops::Range<usize>,
    taken: &[ImplUse],
) -> InitFacts {
    let mut facts = InitFacts::default();
    for x in insts {
        match assigned_binding(body, x) {
            Some(def) => {
                facts.writes.insert(def);
            }
            None => crate::crossing::add_read(body, x, &mut facts),
        }
        let tag = body.tags[x];
        if tag == Tag::ItemRef {
            facts.calls.insert(DefId::from_raw(body.data[x][0]));
        }
        // A default's record is its body and its type arguments.
        if tag == Tag::DefaultCall
            && let [def, _] = *body.record(body.data[x][0])
        {
            facts.calls.insert(DefId::from_raw(def));
        }
        if !tag.is_call() {
            continue;
        }
        match body.callee(x) {
            Some(Callee::Item { def, .. }) => {
                facts.calls.insert(def);
            }
            Some(Callee::TraitMethod { method, choice, .. }) => {
                facts.calls.insert(method);
                let name = cx.lookup.item(method).map(|m| m.name);
                match choice {
                    (ChoiceKind::Impl, d) => {
                        let run = |m: Symbol| Some(m) == name;
                        take_impl(cx, DefId::from_raw(d), method, run, &mut facts);
                    }
                    (ChoiceKind::Builtin, _) => {}
                    (ChoiceKind::Bound | ChoiceKind::TraitValue, _) => {
                        facts.dispatch.insert(method);
                    }
                }
            }
            None => {}
        }
    }
    for u in taken {
        if u.impl_ == DefId::NONE {
            facts.dispatch.insert(u.trait_);
        } else {
            take_impl(cx, u.impl_, u.trait_, |_| true, &mut facts);
        }
    }
    facts
}

/// The top-level binding that instruction `x` of `b` stores as a whole: a
/// write and no read.
fn assigned_binding(b: &Body, x: usize) -> Option<DefId> {
    let place = (b.tags[x] == Tag::Store)
        .then(|| b.decode_place(b.data[x][0]))
        .flatten()?;
    match place.root {
        PlaceRoot::Global(def, _) if place.proj.is_empty() => Some(def),
        _ => None,
    }
}

/// Adds the methods that `run` names of the implementation `def`. What the
/// compiler or a macro writes for it, and what the bounds of its parameters
/// take, are not followed: such a one reaches every implementation of the
/// module that `key`, its trait or a method of it, and the traits of those
/// bounds have.
fn take_impl(
    cx: &BodyCx<'_>,
    def: DefId,
    key: DefId,
    run: impl Fn(Symbol) -> bool,
    facts: &mut InitFacts,
) {
    let Some(item) = cx.lookup.item(def) else {
        facts.dispatch.insert(key);
        return;
    };
    let ItemData::Impl { methods, kind, .. } = &item.data else {
        facts.dispatch.insert(key);
        return;
    };
    facts
        .calls
        .extend(methods.iter().filter(|m| run(m.0)).map(|m| m.1));
    let written = matches!(kind, ImplKind::Written | ImplKind::Error);
    if written && (cx.lookup.own_index.contains_key(&def) || item.generics.is_empty()) {
        return;
    }
    facts.dispatch.insert(key);
    for bound in item.generics.iter().flat_map(|g| &g.bounds) {
        if let TyData::TraitValue { def, .. } = cx.names.pool.get(*bound) {
            facts.dispatch.insert(def);
        }
    }
}

/// [`body`] of a method `def` that the compiler writes, the part `part` of
/// what makes it.
pub(crate) fn generated(cx: &BodyCx<'_>, def: DefId, part: Part) -> StageResult<Option<Body>> {
    let node = NodeIdx::NONE;
    Ok(body(cx, Key { def, part, node })?.map(|(b, ..)| b))
}

/// The body the stage gave for `key`.
fn read(cx: &BodyCx<'_>, key: Key) -> StageResult<Option<(Body, Beside)>> {
    let Some(given) = cx.ported.and_then(|p| p.bodies.get(&key)) else {
        return Ok(None);
    };
    let def = key.def;
    if cx.source_facts.is_some() {
        return Ok(None);
    }
    let names = &cx.names;
    let body = hd_tir::wire::read_body(&given.tir, names.pool, names.paths, names.syms)
        .filter(|b| b.item == def)
        .ok_or_else(|| bug(cx, def, "its body does not read"))?;
    if cx.verify_tir {
        let errs = hd_tir::ir::verify_checked(&body);
        if !errs.is_empty() {
            return Err(VerifyError::bug(Stage::Body, "ported TIR verifier", &errs));
        }
    }
    let beside = hd_types::wire::read_beside(&given.beside, names.pool, names.paths, names.syms)
        .ok_or_else(|| bug(cx, def, "what it has beside its body does not read"))?;
    hd_base::work::add(Counter::StageBodies, 1);
    Ok(Some((body, beside)))
}

/// The `Init` body the stage gave for `item`, the initialization of
/// `module` by its statements `stmts`, with each statement's summary, as
/// [`crate::init::check_init`] gives them. The stage writes it at node 0,
/// the file's root, which declares no function.
///
/// The body does not say what each statement added or how a binding is
/// written, so this reads them:
///
/// - a statement's first instruction is the first one of its own nodes or
///   of a later statement's, since the statements are checked in order;
/// - its facts are those of its instructions, without its own bindings,
///   which its stores make and a chain reads back;
/// - a binding's type is the one its store or its constant value has, and
///   its form is its pattern's.
///
/// `None` when the stage declined the module, or when `stmts` leaves out a
/// statement the stage saw, such as a test's registration. Nothing of the
/// module's state has changed then. Cost: one pass over the body and one
/// over the statements' patterns.
pub(crate) fn init(
    cx: &BodyCx<'_>,
    item: DefId,
    module: &str,
    stmts: &[NodeRef<'_>],
) -> StageResult<Option<(Body, Vec<StmtSummary>)>> {
    let key = Key {
        def: item,
        part: Part::Init,
        node: ROOT,
    };
    let given = cx.ported.is_some_and(|p| p.bodies.contains_key(&key));
    if !given || crate::init::init_statements(&cx.src).len() != stmts.len() {
        return Ok(None);
    }
    let Some((body, beside)) = read(cx, key)? else {
        return Ok(None);
    };
    let facts = statement_facts(cx, item, module, stmts, (&body, &beside.taken))?;
    let mut state = cx.init.borrow_mut();
    state.globals.extend(facts.globals);
    state.constant.extend(facts.constant);
    Ok(Some((body, facts.summaries)))
}

/// What the check of a module's statements records besides its `Init` body.
struct StatementFacts {
    globals: Vec<(Symbol, Global)>,
    constant: Vec<DefId>,
    summaries: Vec<StmtSummary>,
}

/// The facts of the `Init` body `body`, read from it and from its
/// statements' syntax, as [`init`] says.
fn statement_facts(
    cx: &BodyCx<'_>,
    item: DefId,
    module: &str,
    stmts: &[NodeRef<'_>],
    (body, taken): (&Body, &[ImplUse]),
) -> StageResult<StatementFacts> {
    let mut types: HashMap<DefId, Ty> = HashMap::default();
    types.extend(body.const_inits.iter().map(|c| (c.0, c.1)));
    types.extend(body.const_values.iter().map(|c| (c.0, c.1)));
    let constant: Vec<DefId> = types.keys().copied().collect();
    for x in 0..body.len() {
        if body.tags[x] == Tag::Store
            && let Some(p) = body.decode_place(body.data[x][0])
            && let PlaceRoot::Global(def, ty) = p.root
            && p.proj.is_empty()
        {
            types.entry(def).or_insert(ty);
        }
    }
    let end = body.sub_root[0] as usize;
    let mut firsts: Vec<usize> = Vec::with_capacity(stmts.len() + 1);
    for x in 0..end {
        let syn = body.syn[x];
        while syn != NodeIdx::NONE
            && (stmts.get(firsts.len())).is_some_and(|s| s.index().raw() <= syn.raw())
        {
            firsts.push(x);
        }
    }
    firsts.resize(stmts.len() + 1, end);
    let mut globals = Vec::new();
    let mut summaries = Vec::with_capacity(stmts.len());
    // The uses come in no order of the statements: one bucket for each.
    let mut by_stmt: Vec<Vec<ImplUse>> = vec![Vec::new(); stmts.len()];
    for u in taken {
        by_stmt
            .get_mut(u.stmt as usize)
            .ok_or_else(|| bug(cx, item, "an implementation is taken in no statement"))?
            .push(*u);
    }
    for (i, s) in stmts.iter().enumerate() {
        let mut facts = facts_of(cx, body, firsts[i]..firsts[i + 1], &by_stmt[i]);
        let stmt = hd_tir::ir::u32_of(i);
        for (name, mutable) in crate::init::statement_bindings(cx, *s) {
            let def = cx.names.item(module, cx.names.text(name));
            let ty = *types
                .get(&def)
                .ok_or_else(|| bug(cx, item, "a binding has no value"))?;
            facts.reads.remove(&def);
            facts.writes.remove(&def);
            let global = Global {
                def,
                ty,
                stmt,
                at: cx.src.span(*s).lo,
                short: s.kind() == SyntaxKind::ExprStmt,
                mutable,
            };
            globals.push((name, global));
        }
        let span = cx.src.span(*s);
        summaries.push(StmtSummary {
            first_inst: hd_tir::ir::u32_of(firsts[i]),
            lo: span.lo,
            hi: span.hi,
            facts,
        });
    }
    Ok(StatementFacts {
        globals,
        constant,
        summaries,
    })
}
