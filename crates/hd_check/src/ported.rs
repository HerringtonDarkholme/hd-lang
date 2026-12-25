//! Bodies a ported check stage gave (#3384, `crates/hd_tir/DESIGN.md`
//! §4.13.1 "The Check Stage Frame"). The stage hands back finished TIR in
//! its wire form, and [`crate::body::check_fn_body`], which every check of
//! a declared function goes through, takes it in place of its own check.
//! So a caller, the inference of omitted rows and the module's summaries
//! read a ported body as they read a Rust one.

use hd_base::work::Counter;
use hd_base::{DefId, HashMap, NodeIdx, NotImplemented, Stage, StageResult};
use hd_tir::Body;
use hd_tir::ir::VerifyError;
use hd_types::Ty;

use crate::body::BodyCx;
use crate::results::RowFacts;

/// The wire forms of the bodies a stage checked in one module, by the
/// declaration's node: a `@cfg` pair shares its definition.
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
    let Some(bytes) = cx.ported.and_then(|p| p.bodies.get(&node)) else {
        return Ok(None);
    };
    if cx.source_facts.is_some() {
        return Ok(None);
    }
    let bug = |why: &str| {
        let path = cx.names.path(def);
        NotImplemented::bug(
            Stage::Body,
            format!("the ported `check` stage failed on `{path}`: {why}"),
        )
    };
    let names = &cx.names;
    let body = hd_tir::wire::read_body(bytes, names.pool, names.paths, names.syms)
        .filter(|b| b.item == def)
        .ok_or_else(|| bug("its body does not read"))?;
    if cx.verify_tir {
        let errs = hd_tir::ir::verify_checked(&body);
        if !errs.is_empty() {
            return Err(VerifyError::bug(Stage::Body, "ported TIR verifier", &errs));
        }
    }
    // An omitted result is the one the body gave.
    let ret = body
        .value_ty(body.sub_root[0])
        .ok_or_else(|| bug("its body has no root block"))?;
    let facts = crate::crossing::body_facts(&body);
    cx.init.borrow_mut().facts.insert(def, facts);
    hd_base::work::add(Counter::StageBodies, 1);
    let facts = RowFacts {
        fuel_left: Some(cx.fuel),
        ..RowFacts::default()
    };
    Ok(Some((body, ret, facts)))
}
