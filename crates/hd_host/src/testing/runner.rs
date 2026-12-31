use std::cell::RefCell;
use std::rc::Rc;

use super::case::{BodyResult, case_run};
use super::engine::PropertyEngine;
use super::state::{BodyState, State};
use crate::abi::{CaseRecord, EngineStep, PropertyReport};
use crate::testing::files::save_regression;
use hd_run::case::{CaseRun, TestCase};

/// Native adapters retain the store only when `reuse` is true and its
/// previous body succeeded. Fresh bodies run their module init export.
pub trait BodyRunner {
    fn run_body(&mut self, state: State, reuse: bool) -> Result<BodyResult, String>;

    /// Release any retained instance when the whole test case ends,
    /// including early exits caused by provider/file/adapter errors.
    fn finish(&mut self) {}
}

#[derive(Clone)]
struct Attempt {
    draws: BodyState,
    result: BodyResult,
    reused: bool,
}

impl Attempt {
    fn failed(&self) -> bool {
        self.result.trapped || self.result.status != 0
    }
    /// Whether a batch goes on after it: no failure, no end, and no
    /// status in its draw buffer's header (`std-testing.runner.buffer`).
    fn passed(&self) -> bool {
        let status = self.draws.bytes.as_ref().and_then(|b| b.get(4..8));
        !self.failed() && !self.result.ended && status.is_none_or(|s| s == [0; 4])
    }
    fn reusable(&self) -> bool {
        !self.result.trapped && !self.result.ended && self.result.status == 0
    }
    /// The run as the engine reads it (`std.testing.engine.CaseRecord`).
    fn record(&self) -> CaseRecord {
        let panic = self.result.panic.as_ref();
        CaseRecord {
            request: self.draws.plan.clone(),
            buffer: self.draws.bytes.clone(),
            failed: self.failed(),
            ended: self.result.ended,
            skipped: self.result.skipped.clone(),
            category: panic.map(|p| p.category.clone()),
            message: panic.map(|p| p.message.clone()),
            frames: (self.result.frames.iter())
                .map(|(f, at)| i64::from(*f) << 32 | i64::from(*at))
                .collect(),
            shown: self.draws.shown.clone(),
            reused: self.reused,
        }
    }
}

fn body(
    state: &State,
    runner: &mut impl BodyRunner,
    row: u32,
    ordinal: u64,
    reuse: bool,
) -> Result<Attempt, String> {
    state.begin_body(row, ordinal);
    // What a test does is no work of `hd`'s, as what a program does: each test
    // makes an instance of the whole program.
    let result = hd_base::work::uncounted(|| runner.run_body(state.clone(), reuse));
    let draws = state.lock().body.clone();
    state.cleanup_body();
    Ok(Attempt {
        draws,
        result: result?,
        reused: reuse,
    })
}

/// Runs ordinary cases, all table rows, or one sequential property, whose
/// cases `engine`, the worker's property engine, plans.
/// Timing is reported but is deliberately not part of cross-engine parity.
pub fn execute_case(
    case: &TestCase,
    runner: &mut impl BodyRunner,
    engine: Option<Rc<RefCell<PropertyEngine>>>,
    emit: &mut impl FnMut(CaseRun),
) -> Result<(), String> {
    let result = execute_case_inner(case, runner, engine, emit);
    runner.finish();
    result
}

fn execute_case_inner(
    case: &TestCase,
    runner: &mut impl BodyRunner,
    engine: Option<Rc<RefCell<PropertyEngine>>>,
    emit: &mut impl FnMut(CaseRun),
) -> Result<(), String> {
    let state = State::with_engine(case.clone(), engine);
    let first = body(&state, runner, 0, 0, false)?;
    let rows = state.lock().rows;
    if let Some(rows) = rows {
        if rows == 0 {
            emit(CaseRun {
                test: case.test,
                row: Some((0, 0)),
                ..CaseRun::default()
            });
            return Ok(());
        }
        let mut result = case_run(case.test, first.result);
        result.row = Some((0, rows));
        emit(result);
        for row in 1..rows {
            let next = body(&state, runner, row, u64::from(row), false)?;
            let mut result = case_run(case.test, next.result);
            result.row = Some((row, rows));
            emit(result);
        }
        return Ok(());
    }
    if state.lock().property.is_some() {
        execute_property(case, &state, runner, first, emit)
    } else {
        let mut result = case_run(case.test, first.result);
        result.snapshots = first.draws.snapshots;
        emit(result);
        Ok(())
    }
}

/// Runs a property: the engine plans, reproduces, shrinks and reports
/// (`std.testing.engine`); the host runs each case it asks for, in the
/// instance before when that one passed and the engine allows it, and keeps
/// the runs the engine asks it to keep for the report.
fn execute_property(
    case: &TestCase,
    state: &State,
    runner: &mut impl BodyRunner,
    first: Attempt,
    emit: &mut impl FnMut(CaseRun),
) -> Result<(), String> {
    let first_result = first.result.clone();
    let mut total = first.result.us;
    let mut ordinal = 1;
    let mut kept: Vec<Attempt> = Vec::new();
    let mut last = first;
    loop {
        let input = (state.lock().property.as_mut())
            .expect("property")
            .after(last.passed(), || last.record());
        let mut reuse = last.reusable();
        if let Some(input) = input {
            let step = state.lock().step(input)?;
            match step {
                EngineStep::Run { run } => {
                    if run.keep {
                        kept.push(last.clone());
                    }
                    reuse &= !run.fresh;
                    (state.lock().property.as_mut())
                        .expect("property")
                        .retry(run.request);
                }
                EngineStep::Batch { request, count } => {
                    (state.lock().property.as_mut())
                        .expect("property")
                        .batch(request, count);
                }
                EngineStep::Report { report } => {
                    if report.keep {
                        kept.push(last);
                    }
                    return emit_report(case, report, &kept, first_result, total, emit);
                }
            }
        }
        last = body(state, runner, 0, ordinal, reuse)?;
        ordinal += 1;
        total = total.saturating_add(last.result.us);
    }
}

/// The record of the engine's report, and the regression file it saves.
fn emit_report(
    case: &TestCase,
    report: PropertyReport,
    kept: &[Attempt],
    first: BodyResult,
    total: u64,
    emit: &mut impl FnMut(CaseRun),
) -> Result<(), String> {
    let mut result = match report.run {
        Some(at) => {
            let run = kept
                .get(at)
                .ok_or("the property engine reported a run never kept")?;
            case_run(case.test, run.result.clone())
        }
        None if report.failed => CaseRun {
            test: case.test,
            ..CaseRun::default()
        },
        None => case_run(case.test, first),
    };
    if !report.panicked {
        result.status = i64::from(report.failed);
        result.trapped = false;
        result.panic = None;
        result.frames.clear();
    }
    result.stderr.insert_str(0, &report.stderr);
    result.us = total;
    result.input = report.input;
    result.failure = report.failure;
    result.skipped = report.skipped;
    result.notice = report.notice;
    result.overruns = report.overruns;
    result.shrink = report.shrink;
    if let (Some(text), Some((path, _))) = (&report.regression, case.regression()) {
        save_regression(&path, text)?;
    }
    emit(result);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overrun_summary_reaches_native_records_and_json() -> Result<(), String> {
        let summary = "1 case dropped past the draw limits: 256 draws or 16,384 draw-buffer bytes";
        for failed in [false, true] {
            let report = PropertyReport {
                keep: false,
                failed,
                run: None,
                panicked: false,
                stderr: String::new(),
                input: None,
                skipped: None,
                failure: None,
                notice: Some("existing notice".to_owned()),
                overruns: Some(summary.to_owned()),
                regression: None,
                shrink: None,
            };
            let mut emitted = Vec::new();
            emit_report(
                &TestCase::default(),
                report,
                &[],
                BodyResult::default(),
                0,
                &mut |record| emitted.push(record),
            )?;
            assert_eq!(emitted.len(), 1);
            let record = &emitted[0];
            assert_eq!(record.overruns.as_deref(), Some(summary));
            assert_eq!(record.notice.as_deref(), Some("existing notice"));
            assert_eq!(record.status, i64::from(failed));
        }
        Ok(())
    }
}
