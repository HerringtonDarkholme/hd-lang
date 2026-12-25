//! Bodies a ported check stage gave (#3384, `crates/hd_tir/DESIGN.md`
//! §4.13.1 "The Check Stage Frame"). The stage hands back finished TIR in
//! its wire form, and [`crate::body::check_fn_body`], which every check of
//! a declared function goes through, takes it in place of its own check, as
//! [`crate::body::check_default`] does for a default value.
//! So a caller, the inference of omitted rows and the module's summaries
//! read a ported body as they read a Rust one.

use hd_base::work::Counter;
use hd_base::{DefId, HashMap, NodeIdx, NotImplemented, Stage, StageResult};
use hd_syntax::{NodeRef, SyntaxKind};
use hd_tir::Body;
use hd_tir::ir::{PlaceRoot, Tag, VerifyError};
use hd_types::Ty;

use crate::body::BodyCx;
use crate::init::{Global, StmtSummary};
use crate::results::RowFacts;

/// The node of a module's `Init` body: the file's root.
const ROOT: NodeIdx = NodeIdx::from_raw(0);

/// The wire forms of the bodies a stage checked in one module, by the
/// declaration's node, or a default's by its expression's: a `@cfg` pair
/// shares its definition.
#[derive(Debug, Default)]
pub struct Ported {
    bodies: HashMap<NodeIdx, Vec<u8>>,
}

impl Ported {
    pub fn add(&mut self, node: NodeIdx, body: Vec<u8>) {
        self.bodies.insert(node, body);
    }
}

/// The body the stage gave for `def`, declared at `node`, with what a
/// check of it gives: its result type, the inferred one if its declaration
/// omits it, and its row facts. `None` when the
/// stage declined it, or when a tool collects the check's source facts,
/// which a body's TIR does not hold.
///
/// The stage accepts only a body that reports nothing and uses no key, so
/// its row is empty. A body that does not read back as `def`'s is a bug of
/// the stage. Cost: one decode of the body and one pass over it.
pub(crate) fn body(
    cx: &BodyCx<'_>,
    def: DefId,
    node: NodeIdx,
) -> StageResult<Option<(Body, Ty, RowFacts)>> {
    let Some(body) = read(cx, def, node)? else {
        return Ok(None);
    };
    // An omitted result is the one the body gave.
    let ret = body
        .value_ty(body.sub_root[0])
        .ok_or_else(|| bug(cx, def, "its body has no root block"))?;
    let facts = crate::crossing::body_facts(&body);
    cx.init.borrow_mut().facts.insert(def, facts);
    let facts = RowFacts {
        fuel_left: Some(cx.fuel),
        ..RowFacts::default()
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

/// The body the stage gave for `def`, declared at `node`.
fn read(cx: &BodyCx<'_>, def: DefId, node: NodeIdx) -> StageResult<Option<Body>> {
    let Some(bytes) = cx.ported.and_then(|p| p.bodies.get(&node)) else {
        return Ok(None);
    };
    if cx.source_facts.is_some() {
        return Ok(None);
    }
    let names = &cx.names;
    let body = hd_tir::wire::read_body(bytes, names.pool, names.paths, names.syms)
        .filter(|b| b.item == def)
        .ok_or_else(|| bug(cx, def, "its body does not read"))?;
    if cx.verify_tir {
        let errs = hd_tir::ir::verify_checked(&body);
        if !errs.is_empty() {
            return Err(VerifyError::bug(Stage::Body, "ported TIR verifier", &errs));
        }
    }
    hd_base::work::add(Counter::StageBodies, 1);
    Ok(Some(body))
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
    let given = cx.ported.is_some_and(|p| p.bodies.contains_key(&ROOT));
    if !given || crate::init::init_statements(&cx.src).len() != stmts.len() {
        return Ok(None);
    }
    let Some(body) = read(cx, item, ROOT)? else {
        return Ok(None);
    };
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
    for (i, s) in stmts.iter().enumerate() {
        let mut facts = crate::crossing::segment_facts(&body, firsts[i]..firsts[i + 1]);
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
    let mut state = cx.init.borrow_mut();
    state.globals.extend(globals);
    state.constant.extend(constant);
    Ok(Some((body, summaries)))
}
