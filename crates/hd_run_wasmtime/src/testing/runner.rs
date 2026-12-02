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

/// What a run of a property case came to (`std-testing.prop.outcome`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    Passed,
    Discarded,
    DrawLimitExceeded,
    InvalidReplay,
    Failed,
}

/// The failures that report as themselves, which no discard masks (Q9).
const FATAL: [&str; 3] = ["stack-exhausted", "heap-exhausted", "time-limit"];

impl Attempt {
    fn category(&self) -> Option<&str> {
        self.result
            .panic
            .as_ref()
            .map(|panic| panic.category.as_str())
    }

    /// The case's outcome, highest first: a fatal failure; the first of
    /// `InvalidReplay`, `Discarded` and `DrawLimitExceeded` that its draw
    /// buffer's status holds; an ordinary failure; a pass. An engine fault
    /// is an error before any outcome, and `replay_valid` is kept apart.
    fn outcome(&self) -> Outcome {
        let failed = self.result.trapped || self.result.status != 0;
        if failed && self.category().is_some_and(|c| FATAL.contains(&c)) {
            return Outcome::Failed;
        }
        match self.draws.status {
            1 => Outcome::Discarded,
            2 => Outcome::DrawLimitExceeded,
            3 => Outcome::InvalidReplay,
            _ if failed => Outcome::Failed,
            _ => Outcome::Passed,
        }
    }
    fn failed(&self) -> bool {
        !self.result.ended && self.outcome() == Outcome::Failed
    }
    /// Whether an exact replay read the case's nodes as recorded.
    fn replay_valid(&self) -> bool {
        self.draws.status != 3
    }
    /// The category and message a report shows for its failure.
    fn panic_text(&self) -> String {
        self.result
            .panic
            .as_ref()
            .map_or_else(String::new, |panic| {
                format!("{}: {}", panic.category, panic.message)
            })
    }
    fn reusable(&self) -> bool {
        !self.result.trapped && !self.result.ended && self.result.status == 0
    }
}

/// Where a property's failure comes from (`std-testing.prop.origin`): its
/// category, its site, the first raw frame that `frames` does not class
/// hidden, and the site's caller, the next such frame, when the site is a
/// std function's. A resource exhaustion is its category and the
/// outermost frame inside the property case (`p`), or its category alone.
/// Origins compare as raw `(function, offset)` frames, within one run.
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
    let class = |f: u32| frames.as_bytes().get(f as usize).copied();
    if attempt.category().is_some_and(|c| FATAL.contains(&c)) {
        let raw = &attempt.result.frames;
        let case = raw.iter().position(|(f, _)| class(*f) == Some(b'p'));
        return Origin {
            category,
            site: case.and_then(|at| at.checked_sub(1)).map(|at| raw[at]),
            caller: None,
        };
    }
    let mut shown = attempt
        .result
        .frames
        .iter()
        .filter(|(f, _)| class(*f) != Some(b'h'));
    let site = shown.next().copied();
    let caller = site
        .filter(|(f, _)| matches!(class(*f), Some(b's' | b'p')))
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

/// Runtime skipping ends the entire property, including replay or shrinking.
fn skipped(test: u32, body: &BodyResult, total: u64) -> Option<CaseRun> {
    body.skipped.as_ref().map(|_| {
        let mut result = CaseRun::from_body(test, body.clone());
        result.us = total;
        result
    })
}

fn execute_property(
    case: &TestCase,
    state: &State,
    runner: &mut impl BodyRunner,
    first: Attempt,
    emit: &mut impl FnMut(CaseRun),
) -> Result<(), String> {
    // A regression file in another format is ignored with its notice
    // (`std-testing.prop.regression-unsupported`).
    let notice = state.lock().notice.map(str::to_owned);
    let emit = &mut |mut run: CaseRun| {
        run.notice.clone_from(&notice);
        emit(run);
    };
    let first_result = first.result.clone();
    let mut total = first.result.us;
    let mut ordinal = 1;
    let mut current = first;
    loop {
        if let Some(result) = skipped(case.test, &current.result, total) {
            emit(result);
            return Ok(());
        }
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
                // An exact replay of the nodes the case drew.
                plan.replay.clone_from(&of.draws.nodes);
                plan.mode = 2;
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
            let mut note = String::new();
            if current.reused
                && let Some(replayed) = replay(&mut ordinal, &mut total, &current)?
            {
                if let Some(result) = skipped(case.test, &replayed.result, total) {
                    emit(result);
                    return Ok(());
                }
                if !replayed.result.ended && (!replayed.failed() || !replayed.replay_valid()) {
                    ending = Some(match replayed.outcome() {
                        Outcome::Passed => "passed",
                        Outcome::Failed | Outcome::InvalidReplay => "drew other nodes",
                        _ => "was discarded",
                    });
                } else if origin(&replayed, &case.frames) != origin(&current, &case.frames) {
                    // Discovery ran in a shared instance; a second fresh
                    // replay decides between earlier cases' state and
                    // nondeterminism (`std-testing.prop.reproduce`).
                    let again = replay(&mut ordinal, &mut total, &current)?.expect("a plan");
                    if let Some(result) = skipped(case.test, &again.result, total) {
                        emit(result);
                        return Ok(());
                    }
                    if !again.failed()
                        || origin(&again, &case.frames) != origin(&replayed, &case.frames)
                    {
                        ending = Some(
                            "failed elsewhere when replayed in a fresh instance, and replayed again it did not fail there",
                        );
                    }
                }
                if ending.is_none() {
                    if origin(&replayed, &case.frames) != origin(&current, &case.frames) {
                        note = format!(
                            "first found at `{}` (state-dependent); shrinking `{}`\n",
                            current.panic_text(),
                            replayed.panic_text()
                        );
                    }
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
                        Ok(if next.result.skipped.is_some() {
                            property::Trial::Stopped(next)
                        } else if next.draws.plan.is_none() {
                            property::Trial::Unavailable
                        } else if next.failed() && origin(&next, &case.frames) == target {
                            property::Trial::Candidate(next)
                        } else {
                            property::Trial::NotFailed
                        })
                    },
                )?;
                if let Some(result) = skipped(case.test, &failing.result, total) {
                    emit(result);
                    return Ok(());
                }
                if let Some(path) = &case.regression {
                    let origin = failing.category().unwrap_or("failure").to_owned();
                    save_regression(path, &origin, &failing.draws.nodes)?;
                }
            }
            failing.result.us = total;
            failing.result.stderr.insert_str(0, &note);
            let mut result = CaseRun::from_body(case.test, failing.result);
            // A generator that trapped shows no input: its drawn prefix.
            result.input = Some(failing.draws.shown.unwrap_or_else(|| {
                let nodes: Vec<String> = (failing.draws.nodes.chunks_exact(2))
                    .map(|node| crate::testing::files::node_text(node[0], node[1]))
                    .collect();
                format!("the generator trapped after drawing [{}]", nodes.join(", "))
            }));
            emit(result);
            return Ok(());
        }
        let reuse = current.reusable();
        {
            let mut state = state.lock();
            let property = state.property.as_mut().expect("property");
            let outcome = current.outcome();
            if matches!(outcome, Outcome::Discarded | Outcome::DrawLimitExceeded) {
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
            } else if let Some(plan) = current
                .draws
                .plan
                .as_ref()
                .filter(|_| outcome == Outcome::Passed)
            {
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
