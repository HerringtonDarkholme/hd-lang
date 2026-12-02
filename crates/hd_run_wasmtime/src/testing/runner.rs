use super::case::{BodyResult, CaseRun, TestCase};
use super::state::{BodyState, State};
use crate::testing::files::save_regression;
use crate::testing::property::{self, PlanKind};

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
        !self.result.ended && (self.result.trapped || self.result.status != 0) && !self.discarded()
    }
    fn discarded(&self) -> bool {
        // The host's recorded panic, never the standard error text, which
        // a program's own message could imitate.
        let discard = self.result.panic.as_ref().is_some_and(|panic| {
            panic.category == "explicit-panic" && panic.message == "std.testing: case discarded"
        });
        self.result.trapped && self.draws.shown.is_none() && discard
    }
    fn reusable(&self) -> bool {
        !self.result.trapped && !self.result.ended && self.result.status == 0
    }
}

/// Where a property's failure comes from (`std-testing.prop.origin`): its
/// category, its site, the first raw frame that `frames` does not class
/// hidden, and the site's caller, the next such frame, when the site is a
/// std function's. A resource exhaustion is its category alone. Origins
/// compare as raw `(function, offset)` frames, within one run.
#[derive(Debug, PartialEq, Eq)]
struct Origin {
    category: Option<String>,
    site: Option<(u32, u32)>,
    caller: Option<(u32, u32)>,
}

fn origin(attempt: &Attempt, frames: &str) -> Origin {
    let category = attempt
        .result
        .panic
        .as_ref()
        .map(|panic| panic.category.clone());
    if matches!(
        category.as_deref(),
        Some("stack-exhausted" | "heap-exhausted" | "time-limit")
    ) {
        return Origin {
            category,
            site: None,
            caller: None,
        };
    }
    let class = |f: u32| frames.as_bytes().get(f as usize).copied();
    let mut shown = attempt
        .result
        .frames
        .iter()
        .filter(|(f, _)| class(*f) != Some(b'h'));
    let site = shown.next().copied();
    let caller = site
        .filter(|(f, _)| class(*f) == Some(b's'))
        .and_then(|_| shown.next().copied());
    Origin {
        category,
        site,
        caller,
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
    let result = runner.run_body(state.clone(), reuse);
    let draws = state.lock().body.clone();
    state.cleanup_body();
    Ok(Attempt {
        draws,
        result: result?,
        reused: reuse,
    })
}

/// Runs ordinary cases, all table rows, or one sequential property.
/// Timing is reported but is deliberately not part of cross-engine parity.
pub fn execute_case(
    case: &TestCase,
    runner: &mut impl BodyRunner,
    emit: &mut impl FnMut(CaseRun),
) -> Result<(), String> {
    let result = execute_case_inner(case, runner, emit);
    runner.finish();
    result
}

fn execute_case_inner(
    case: &TestCase,
    runner: &mut impl BodyRunner,
    emit: &mut impl FnMut(CaseRun),
) -> Result<(), String> {
    let state = State::new(case.clone());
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
        let mut result = CaseRun::from_body(case.test, first.result);
        result.row = Some((0, rows));
        emit(result);
        for row in 1..rows {
            let next = body(&state, runner, row, u64::from(row), false)?;
            let mut result = CaseRun::from_body(case.test, next.result);
            result.row = Some((row, rows));
            emit(result);
        }
        return Ok(());
    }
    if state.lock().property.is_some() {
        execute_property(case, &state, runner, first, emit)
    } else {
        let mut result = CaseRun::from_body(case.test, first.result);
        result.snapshots = first.draws.snapshots;
        emit(result);
        Ok(())
    }
}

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
    let mut current = first;
    loop {
        if current.result.ended {
            break;
        }
        if current.failed() {
            let mut replay = |ordinal: &mut u64,
                              total: &mut u64,
                              of: &Attempt|
             -> Result<Option<Attempt>, String> {
                let Some(mut plan) = of.draws.plan.clone() else {
                    return Ok(None);
                };
                plan.replay.clone_from(&of.draws.draws);
                state
                    .lock()
                    .property
                    .as_mut()
                    .expect("property")
                    .retry(plan);
                let replayed = body(state, runner, 0, *ordinal, false)?;
                *ordinal += 1;
                *total = total.saturating_add(replayed.result.us);
                Ok(Some(replayed))
            };
            let mut ending = None;
            if current.reused
                && let Some(replayed) = replay(&mut ordinal, &mut total, &current)?
            {
                if !replayed.result.ended && (!replayed.failed() || replayed.discarded()) {
                    ending = Some(if replayed.discarded() {
                        "was discarded"
                    } else {
                        "passed"
                    });
                } else if origin(&replayed, &case.frames) != origin(&current, &case.frames) {
                    // Discovery ran in a shared instance; a second fresh
                    // replay decides between earlier cases' state and
                    // nondeterminism (`std-testing.prop.reproduce`).
                    let again = replay(&mut ordinal, &mut total, &current)?.expect("a plan");
                    if !again.failed()
                        || origin(&again, &case.frames) != origin(&replayed, &case.frames)
                    {
                        ending = Some(
                            "failed elsewhere when replayed in a fresh instance, and replayed again it did not fail there",
                        );
                    }
                }
                if ending.is_none() {
                    current = replayed;
                }
            }
            if let Some(ended) = ending {
                let seed = current.draws.plan.as_ref().map_or(0, |plan| plan.seed);
                let input = current.draws.shown.clone().unwrap_or_default();
                let failure = if ended.starts_with("failed") {
                    format!("input {input} (seed {seed}) {ended}; the property is nondeterministic")
                } else {
                    format!(
                        "input {input} (seed {seed}) failed only after earlier cases ran in the same instance and {ended} when replayed in a fresh instance; the property depends on state left by earlier cases"
                    )
                };
                let mut result = CaseRun::from_body(case.test, current.result);
                result.status = 1;
                result.trapped = false;
                result.panic = None;
                result.frames.clear();
                result.us = total;
                result.input = Some(input);
                result.failure = Some(failure);
                emit(result);
                return Ok(());
            }
            let plan = current.draws.plan.clone();
            let target = origin(&current, &case.frames);
            // A failure of the expected category passes, unshrunk and
            // unsaved (`std-testing.prop.expect-panic`).
            let expected = case.expect_panic.is_some() && case.expect_panic == target.category;
            let mut failing = current;
            if let Some(plan) = plan.filter(|plan| {
                plan.kind != PlanKind::Example && !failing.draws.unavailable && !expected
            }) {
                let budget = state.lock().property.as_ref().expect("property").shrink;
                failing = property::shrink(
                    failing,
                    budget,
                    |attempt| &attempt.draws.draws,
                    |stream| {
                        state
                            .lock()
                            .property
                            .as_mut()
                            .expect("property")
                            .replay(stream.to_vec(), plan.size);
                        let next = body(state, runner, 0, ordinal, false)?;
                        ordinal += 1;
                        total = total.saturating_add(next.result.us);
                        // Only a failure at the target's origin counts
                        // (`std-testing.prop.origin`).
                        Ok(if next.draws.plan.is_none() {
                            property::Trial::Unavailable
                        } else if next.failed() && origin(&next, &case.frames) == target {
                            property::Trial::Candidate(next)
                        } else {
                            property::Trial::NotFailed
                        })
                    },
                )?;
                if let Some(path) = &case.regression {
                    save_regression(path, &failing.draws.draws)?;
                }
            }
            failing.result.us = total;
            let mut result = CaseRun::from_body(case.test, failing.result);
            result.input = Some(failing.draws.shown.unwrap_or_default());
            emit(result);
            return Ok(());
        }
        let reuse = current.reusable();
        {
            let mut state = state.lock();
            let property = state.property.as_mut().expect("property");
            if current.discarded() {
                property.discarded += 1;
                if property.discarded > 10 * u64::from(property.cases) {
                    emit(CaseRun {
                        test: case.test,
                        status: 1,
                        stderr: format!(
                            "the property discarded {} cases, more than 10 times its {} cases\n",
                            property.discarded, property.cases
                        ),
                        us: total,
                        ..CaseRun::default()
                    });
                    return Ok(());
                }
            } else if let Some(plan) = &current.draws.plan {
                property.pass(plan.kind);
            }
            if !property.more() {
                break;
            }
        }
        current = body(state, runner, 0, ordinal, reuse)?;
        ordinal += 1;
        total = total.saturating_add(current.result.us);
    }
    let mut result = CaseRun::from_body(case.test, first_result);
    result.status = 0;
    result.trapped = false;
    result.panic = None;
    result.frames.clear();
    result.us = total;
    emit(result);
    Ok(())
}
