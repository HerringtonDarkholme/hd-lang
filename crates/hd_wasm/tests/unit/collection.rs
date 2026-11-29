//! Invalid mono metadata is not expressible as a checked hd program.
use hd_testkit::stages::{Build, Program};
use hd_tir::ir::Body;
use hd_types::TyData;
use hd_wasm::Input;
use std::cell::Cell;

struct Unplanned;

impl hd_mono::plan::Planner for Unplanned {
    fn plan(
        &self,
        _: hd_base::DefId,
        _: &Body,
        _: &dyn hd_mono::ProgramEnv,
    ) -> Option<std::sync::Arc<hd_mono::plan::BodyPlan>> {
        None
    }

    fn spec_depth(&self) -> u32 {
        0 // No specialization plan is installed in this internal-error check.
    }
}

thread_local! {
    static SUB_BODY_CHECKS: Cell<usize> = const { Cell::new(0) };
}

fn inspect_sub_body_limit(input: &Input<'_>, path: &str, body: &Body) -> Option<Body> {
    if !path.ends_with("/apply") {
        return None;
    }
    let table = &input.collected.table;
    let args = table
        .item
        .iter()
        .zip(&table.args)
        .find_map(|(&item, &args)| {
            (item == body.item && !input.pool.list_items(args).is_empty()).then_some(args)
        })
        .expect("the existing fixture instantiates apply for a closure");
    let mut args = input.pool.list_items(args).to_vec();
    let TyData::Closure {
        item,
        args: captured_args,
        sig,
        captures,
        writes,
        ..
    } = input.pool.get(args[0])
    else {
        panic!("apply's concrete argument is a closure's own type");
    };
    args[0] = input.pool.intern_ty(&TyData::Closure {
        item,
        sub: u32::from(u16::MAX) + 1,
        args: captured_args,
        sig,
        captures,
        writes,
    });
    let result = hd_mono::collect_fixtures(
        input.pool,
        input.env,
        &hd_types::solver::TableSolver,
        &[],
        &[(body.item, input.pool.list(&args))],
        &Unplanned,
    );
    let error = result.expect_err("an out-of-range internal sub-body must stop collection");
    assert!(error.bug);
    assert!(format!("{error:?}").contains("a closure type's sub-body past the sub-body limit"));
    SUB_BODY_CHECKS.set(SUB_BODY_CHECKS.get() + 1);
    None
}

#[test]
fn collection_reports_an_internal_closure_sub_body_outside_its_index_type() {
    SUB_BODY_CHECKS.set(0);
    let program = Program::new(include_str!(
        "../cases/closure-types/a-call-through-a-closure-type-is-direct.hd"
    ))
    .expect("existing checked stage case");
    hd_wasm::testing::emit::with_body_transform(inspect_sub_body_limit, || {
        assert!(hd_testkit::stages::view("wat", Build::default(), &program).is_some());
    });
    assert!(
        SUB_BODY_CHECKS.get() > 0,
        "the generic closure instance was inspected"
    );
}

/// Deliberately corrupt only the Drop selection result. Other selection
/// and all program metadata come from the real program and table solver.
struct BodylessDrop {
    drop_trait: hd_base::DefId,
}

impl hd_types::solver::Solver for BodylessDrop {
    fn solve(
        &self,
        cx: &mut hd_types::solver::SolveCx<'_>,
        goal: &hd_types::solver::Goal,
        fuel: &mut hd_base::Fuel,
    ) -> hd_base::StageResult<hd_types::solver::Answer> {
        hd_types::solver::Solver::solve(&hd_types::solver::TableSolver, cx, goal, fuel)
    }

    fn select(
        &self,
        cx: &mut hd_types::solver::SolveCx<'_>,
        goal: hd_types::solver::ConcreteTraitRef,
    ) -> hd_base::StageResult<hd_types::solver::Selection> {
        if goal.0.trait_ == self.drop_trait {
            Ok(hd_types::solver::Selection::Builtin(
                hd_types::solver::BuiltinImpl::Any,
            ))
        } else {
            hd_types::solver::Solver::select(&hd_types::solver::TableSolver, cx, goal)
        }
    }
}

thread_local! {
    static DROP_CHECKS: Cell<usize> = const { Cell::new(0) };
}

fn inspect_drop_target(input: &Input<'_>, path: &str, body: &Body) -> Option<Body> {
    if !path.ends_with("/moved") {
        return None;
    }
    let (drop_trait, _) = input.env.drop_items().expect("std runtime defines Drop");
    let result = hd_mono::collect_fixtures(
        input.pool,
        input.env,
        &BodylessDrop { drop_trait },
        &[],
        &[(body.item, hd_types::TyList::EMPTY)],
        &Unplanned,
    );
    let error = result.expect_err("a builtin Drop selection has no ordinary hd body");
    assert!(error.bug);
    assert_eq!(
        error.what,
        "a `std.rt.Drop` implementation without an hd body"
    );
    DROP_CHECKS.set(DROP_CHECKS.get() + 1);
    None
}

#[test]
fn collection_reports_a_drop_selection_without_an_hd_body() {
    DROP_CHECKS.set(0);
    let program = Program::new(include_str!(
        "../cases/emitter/a-local-struct-field-write.hd"
    ))
    .expect("existing checked struct stage case");
    hd_wasm::testing::emit::with_body_transform(inspect_drop_target, || {
        assert!(hd_testkit::stages::view("wat", Build::default(), &program).is_some());
    });
    assert!(DROP_CHECKS.get() > 0, "the struct body was inspected");
}
