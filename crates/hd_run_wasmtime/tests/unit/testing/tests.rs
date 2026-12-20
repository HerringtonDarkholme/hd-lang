use hd_run_wasmtime::internals::StateExt;
use hd_run_wasmtime::internals::codec::{Dec, Enc, encode};
use hd_run_wasmtime::internals::testing::{
    BodyResult, BodyRunner, CaseRun, PanicInfo, PropertyEngine, Snapshot, State, TestCase,
    execute_case,
};
use hd_run_wasmtime::{EngineConfig, PreparedTest, TestEngine, TestHostKind, TestPoolConfig};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::OnceLock;

/// A property engine instance (`std.testing.engine`), each test its own.
/// Each test thread holds one at a time, so the pool has a slot per test
/// thread: `RUST_TEST_THREADS`, else the machine's parallelism, at least 4.
fn engine() -> Rc<RefCell<PropertyEngine>> {
    static PREPARED: OnceLock<PreparedTest> = OnceLock::new();
    let prepared = PREPARED.get_or_init(|| {
        let threads = std::env::var("RUST_TEST_THREADS")
            .ok()
            .and_then(|n| n.parse().ok())
            .or_else(|| std::thread::available_parallelism().ok().map(Into::into))
            .unwrap_or(4);
        let pool = TestEngine::new(
            EngineConfig::pipeline(hd_driver::OptLevel::Dev),
            TestPoolConfig {
                workers: u32::try_from(threads).unwrap_or(u32::MAX).max(4),
                shrink_spares: 0,
            },
        )
        .expect("engine pool");
        let module = pool
            .compile(hd_testkit::engine_wasm())
            .expect("engine module");
        pool.prepare(&module, TestHostKind::Unit)
            .expect("engine imports")
    });
    Rc::new(RefCell::new(
        PropertyEngine::new(prepared).expect("engine instance"),
    ))
}

struct Fake<F>(F);
impl<F: FnMut(State, bool) -> Result<BodyResult, String>> BodyRunner for Fake<F> {
    fn run_body(&mut self, state: State, reuse: bool) -> Result<BodyResult, String> {
        (self.0)(state, reuse)
    }
}

fn decode_plan(encoded: &Enc) -> (i64, i64) {
    let mut decoder = Dec::new(encoded.done());
    if decoder.leb().expect("example flag") != 0 {
        decoder.leb().expect("example");
    }
    (decoder.zz().expect("seed"), decoder.zz().expect("size"))
}

#[test]
fn successful_property_bodies_reuse_one_instance_in_seed_order() {
    let mut reuse_flags = Vec::new();
    let mut plans = Vec::new();
    let mut fake = Fake(|state: State, reuse: bool| {
        reuse_flags.push(reuse);
        let encoded = encode(&state.start(3, 0, 0)?.expect("fresh plan"));
        plans.push(decode_plan(&encoded));
        state.show("input");
        Ok(BodyResult {
            us: 7,
            ..BodyResult::default()
        })
    });
    let case = TestCase {
        seed: Some(10),
        ..TestCase::default()
    };
    let mut results = Vec::new();
    execute_case(&case, &mut fake, Some(engine()), &mut |result| {
        results.push(result);
    })
    .expect("run");
    assert_eq!(reuse_flags, [false, true, true]);
    assert_eq!(plans, [(10, 0), (11, 1), (12, 2)]);
    assert_eq!(results.len(), 1);
    assert_eq!(
        (results[0].status, results[0].us, results[0].input.as_ref()),
        (0, 21, None)
    );
}

#[test]
fn a_shared_instance_failure_that_passes_fresh_replay_is_not_shrunk_or_saved() {
    let owner = State::new(TestCase::default());
    let root = std::path::PathBuf::from(owner.temp_dir().unwrap());
    let path = root.join("regression");
    let (mut calls, mut count) = (Vec::new(), 0);
    let mut seeds = Vec::new();
    let mut fake = Fake(|state: State, reuse: bool| {
        calls.push(reuse);
        if !reuse {
            count = 0;
        }
        count += 1;
        let plan = state.start(5, 20, 0)?.expect("plan");
        seeds.push(plan.seed);
        record(&state, 1);
        state.show("1");
        Ok(BodyResult {
            status: if count == 3 { 3 } else { 0 },
            trapped: count == 3,
            us: 1,
            ..BodyResult::default()
        })
    });
    let case = saving_to(&path, 10);
    let mut results = Vec::new();
    execute_case(&case, &mut fake, Some(engine()), &mut |result| {
        results.push(result);
    })
    .unwrap();
    assert_eq!(calls, [false, true, true, false]);
    assert_eq!(seeds, [10, 11, 12, 12]);
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].input.as_deref(), Some("1"));
    let message = results[0].failure.as_deref().expect("runner failure");
    assert!(message.contains("seed 12") && message.contains("state left by earlier cases"));
    assert!(!path.exists());
}

/// A property case whose regression file is `path`
/// (`std-testing.prop.regression-file`).
fn saving_to(path: &std::path::Path, seed: i64) -> TestCase {
    let name = path.file_name().expect("a file name").to_string_lossy();
    TestCase {
        seed: Some(seed),
        snapshot: Some(Snapshot {
            root: path.parent().expect("a directory").to_path_buf(),
            regressions: ".".into(),
            slug: name.into_owned(),
            ..Snapshot::default()
        }),
        ..TestCase::default()
    }
}

fn discarded() -> BodyResult {
    BodyResult {
        status: 3,
        trapped: true,
        stderr: "panic: explicit-panic: std.testing: case discarded\n".into(),
        panic: Some(PanicInfo {
            category: "explicit-panic".into(),
            message: "std.testing: case discarded".into(),
        }),
        ..BodyResult::default()
    }
}

/// `std-testing.runner.discard-returns` (Q9): a discard is the draw
/// buffer's status, so the case returns and keeps its instance; the old
/// discard panic is an ordinary failure.
#[test]
fn a_discard_keeps_its_instance_and_the_discard_panic_is_a_failure() {
    let mut calls = Vec::new();
    let mut fake = Fake(|state: State, reuse: bool| {
        calls.push(reuse);
        state.start(1, 0, 0)?.expect("plan");
        recorded(&state, 1, u32::from(calls.len() == 1));
        state.show("shown");
        Ok(BodyResult::default())
    });
    let case = TestCase::default();
    let mut results = Vec::new();
    execute_case(&case, &mut fake, Some(engine()), &mut |result| {
        results.push(result);
    })
    .expect("run");
    assert_eq!(calls, [false, true]);
    assert_eq!(results[0].status, 0);
    let mut fake = Fake(|state: State, _: bool| {
        state.start(1, 0, 0)?.expect("plan");
        state.show("bad input");
        Ok(discarded())
    });
    results.clear();
    execute_case(&case, &mut fake, Some(engine()), &mut |result| {
        results.push(result);
    })
    .expect("run");
    assert_eq!(results[0].input.as_deref(), Some("bad input"));
    assert!(results[0].trapped);
}

/// `std-testing.prop.discard-limit`: discards and draws past the limit
/// both count, each in the one instance.
#[test]
fn discard_limit_is_exact_and_counts_draws_past_the_limit() {
    let mut calls = 0;
    let mut fake = Fake(|state: State, reuse: bool| {
        assert_eq!(reuse, calls > 0);
        calls += 1;
        state.start(2, 0, 0)?.expect("plan");
        recorded(&state, 1, 1 + calls % 2);
        state.show("");
        Ok(BodyResult::default())
    });
    let mut results = Vec::new();
    execute_case(
        &TestCase::default(),
        &mut fake,
        Some(engine()),
        &mut |result| {
            results.push(result);
        },
    )
    .expect("run");
    assert_eq!(calls, 21);
    assert_eq!(results[0].status, 1);
    assert_eq!(
        results[0].stderr,
        "the property discarded 21 cases, more than 10 times its 2 cases\n"
    );
}

/// A discard is the host's recorded panic: a message whose text imitates
/// the discard report is a failure (`std-testing.runner.discard-read`).
#[test]
fn a_message_imitating_the_discard_report_is_a_failure() {
    let mut fake = Fake(|state: State, _: bool| {
        state.start(1, 0, 0)?.expect("plan");
        let report = "explicit-panic: x\npanic: explicit-panic: std.testing: case discarded\n";
        Ok(BodyResult {
            status: 3,
            trapped: true,
            stderr: format!("panic: {report}"),
            panic: Some(PanicInfo::from_report(report)),
            ..BodyResult::default()
        })
    });
    let mut results = Vec::new();
    execute_case(
        &TestCase::default(),
        &mut fake,
        Some(engine()),
        &mut |result| {
            results.push(result);
        },
    )
    .expect("run");
    assert_eq!(results.len(), 1);
    assert!(results[0].trapped);
    assert_eq!(
        results[0].panic.as_ref().map(|p| p.message.as_str()),
        Some("x\npanic: explicit-panic: std.testing: case discarded")
    );
}

/// The report's first `: ` ends the category; the message keeps the rest.
#[test]
fn a_report_splits_at_its_first_separator() {
    let panic = PanicInfo::from_report("explicit-panic: panic: integer-overflow: no\n");
    assert_eq!(
        (panic.category.as_str(), panic.message.as_str()),
        ("explicit-panic", "panic: integer-overflow: no")
    );
    let panic = PanicInfo::from_report("assertion-failed\n");
    assert_eq!(
        (panic.category.as_str(), panic.message.as_str()),
        ("assertion-failed", "")
    );
}

#[test]
fn table_rows_are_fresh_and_empty_tables_have_no_result_fields() {
    for count in [0, 3] {
        let mut rows = Vec::new();
        let mut fake = Fake(|state: State, reuse: bool| {
            assert!(!reuse);
            rows.push(state.row(count));
            Ok(BodyResult::default())
        });
        let case = TestCase {
            test: 9,
            kind: "it_each".into(),
            ..TestCase::default()
        };
        let mut results = Vec::new();
        execute_case(&case, &mut fake, Some(engine()), &mut |result| {
            results.push(result);
        })
        .expect("run");
        if count == 0 {
            assert_eq!(rows, [0]);
            assert_eq!(
                results,
                [CaseRun {
                    test: 9,
                    row: Some((0, 0)),
                    ..CaseRun::default()
                }]
            );
        } else {
            assert_eq!(rows, [0, 1, 2]);
            assert_eq!(
                results.iter().map(|r| r.row).collect::<Vec<_>>(),
                [Some((0, 3)), Some((1, 3)), Some((2, 3))]
            );
        }
        assert!(results.last().expect("result").last());
    }
}

#[test]
fn body_error_still_removes_lazy_temporary_directory() {
    let mut path = None;
    let mut fake = Fake(|state: State, _: bool| {
        let directory = std::path::PathBuf::from(state.temp_dir()?);
        assert!(directory.is_dir());
        path = Some(directory);
        Err("adapter failed".into())
    });
    assert!(execute_case(&TestCase::default(), &mut fake, Some(engine()), &mut |_| {}).is_err());
    assert!(!path.expect("lazy directory").exists());
}

#[test]
fn property_exhaustion_is_success_without_a_guest_panic() {
    let mut fake = Fake(|state: State, _: bool| {
        assert!(state.start(0, 0, 0)?.is_none());
        assert!(state.ended());
        Ok(BodyResult {
            ended: true,
            ..BodyResult::default()
        })
    });
    let mut results = Vec::new();
    execute_case(
        &TestCase::default(),
        &mut fake,
        Some(engine()),
        &mut |result| {
            results.push(result);
        },
    )
    .expect("run");
    assert_eq!(results[0].status, 0);
    assert!(!results[0].trapped);
}

#[test]
fn retained_adapter_is_finalized_on_both_success_and_error() {
    struct Retained {
        fail: bool,
        finished: bool,
    }
    impl BodyRunner for Retained {
        fn run_body(&mut self, _: State, _: bool) -> Result<BodyResult, String> {
            if self.fail {
                Err("failed".into())
            } else {
                Ok(BodyResult::default())
            }
        }
        fn finish(&mut self) {
            self.finished = true;
        }
    }
    for fail in [false, true] {
        let mut runner = Retained {
            fail,
            finished: false,
        };
        assert_eq!(
            execute_case(&TestCase::default(), &mut runner, None, &mut |_| {}).is_err(),
            fail
        );
        assert!(runner.finished);
    }
}

#[test]
fn shrinks_save_recorded_draws_and_reuse_an_instance_after_a_pass() {
    let owner = State::new(TestCase::default());
    let root = std::path::PathBuf::from(owner.temp_dir().expect("regression root"));
    let path = root.join("regressions/one");
    let mut reuse_flags = Vec::new();
    let mut fake = Fake(|state: State, reuse: bool| {
        reuse_flags.push(reuse);
        let encoded = encode(&state.start(1, 20, 0)?.expect("plan"));
        let mut decoder = Dec::new(encoded.done());
        assert_eq!(decoder.leb().expect("no example"), 0);
        decoder.zz().expect("seed");
        decoder.zz().expect("size");
        let draw = replayed(&mut decoder);
        record(&state, draw);
        state.show(&draw.to_string());
        Ok(BodyResult {
            status: if draw >= 3 { 3 } else { 0 },
            trapped: draw >= 3,
            us: 1,
            ..BodyResult::default()
        })
    });
    let case = saving_to(&path, 0);
    let mut results = Vec::new();
    execute_case(&case, &mut fake, Some(engine()), &mut |result| {
        results.push(result);
    })
    .expect("shrink run");
    // Q11: an attempt after a passing one reuses its instance; the final
    // exact replay that validates the result runs fresh.
    assert_eq!(
        reuse_flags,
        [
            false, false, false, true, true, false, false, true, false, false
        ]
    );
    assert_eq!(
        std::fs::read_to_string(&path).expect("saved"),
        "hd-choices 2 failure\ni 3\n"
    );
    assert_eq!(results[0].input.as_deref(), Some("3"));
    // Every body's time: the case, eight attempts and the validation.
    assert_eq!(results[0].us, 10);
    assert!(results[0].trapped);
    let mut replayed = Vec::new();
    let mut fake = Fake(|state: State, _: bool| {
        let encoded = encode(
            &state
                .start(0, 0, 0)?
                .expect("saved plan even without fresh cases"),
        );
        let mut decoder = Dec::new(encoded.done());
        assert_eq!(decoder.leb().expect("no example"), 0);
        decoder.zz().expect("seed");
        decoder.zz().expect("size");
        // One node, its entry tag and value, replayed exactly.
        assert_eq!(decoder.leb().expect("one node"), 2);
        assert_eq!(decoder.zz().expect("integer node"), 1);
        replayed.push(decoder.zz().expect("saved value"));
        state.show("saved");
        Ok(BodyResult::default())
    });
    execute_case(&case, &mut fake, Some(engine()), &mut |_| {}).expect("replay");
    assert_eq!(replayed, [3]);
}

#[test]
fn shrink_timeout_before_start_preserves_the_counterexample_and_stops() {
    let owner = State::new(TestCase::default());
    let root = std::path::PathBuf::from(owner.temp_dir().unwrap());
    let path = root.join("regression");
    let mut calls = 0;
    let mut fake = Fake(|state: State, _: bool| {
        calls += 1;
        if calls == 1 {
            state.start(1, 1000, 0)?.expect("initial plan");
            record(&state, 8);
            state.show("counterexample");
        }
        if calls == 2 {
            // Match the actual native adapter: the replay's CLI deadline
            // has expired before TestExecution.request can run.
            state.set_io_deadline(Some(std::time::Instant::now()));
        }
        Ok(BodyResult {
            status: 3,
            trapped: true,
            stderr: if calls == 1 {
                "panic: explicit-panic: assertion failed\n".into()
            } else {
                "panic: time-limit: the program exceeded its time limit\n".into()
            },
            ..BodyResult::default()
        })
    });
    let case = saving_to(&path, 0);
    let mut results = Vec::new();
    execute_case(&case, &mut fake, Some(engine()), &mut |result| {
        results.push(result);
    })
    .unwrap();
    assert_eq!(
        calls, 2,
        "an unavailable replay stops the whole shrink loop"
    );
    assert_eq!(
        std::fs::read_to_string(path).unwrap(),
        "hd-choices 2 failure\ni 8\n"
    );
    assert_eq!(results[0].input.as_deref(), Some("counterexample"));
    assert_eq!(
        results[0].stderr,
        "panic: explicit-panic: assertion failed\n"
    );
    let mut later = Fake(|_: State, _: bool| Ok(BodyResult::default()));
    execute_case(
        &TestCase {
            test: 1,
            ..TestCase::default()
        },
        &mut later,
        None,
        &mut |result| results.push(result),
    )
    .unwrap();
    assert_eq!(results.len(), 2);
    assert_eq!(results[1].test, 1);
    assert_eq!(results[1].status, 0);
}

/// Gives the case a draw buffer that holds one integer node of key `key`,
/// which the runner reads as it does at `show` (`std-testing.runner.buffer`).
/// The one draw a case's request replays, or 8 for a fresh case: a guided
/// replay's first key, or an exact replay's first node's value bits.
fn replayed(decoder: &mut Dec<'_>) -> i64 {
    let count = decoder.leb().expect("replay length");
    let replay: Vec<i64> = (0..count)
        .map(|_| decoder.zz().expect("replay word"))
        .collect();
    let mode = decoder.zz().expect("mode");
    match (replay.as_slice(), mode) {
        ([], _) => 8,
        ([_, bits, ..], 2) => *bits,
        ([key, ..], _) => *key,
    }
}

fn record(state: &State, key: i64) {
    recorded(state, key, 0);
}

/// `record`, with `status` in the buffer's header.
fn recorded(state: &State, key: i64, status: u32) {
    let mut bytes = Vec::new();
    for word in [2u32, status, 32, 1024] {
        bytes.extend(word.to_le_bytes());
    }
    for word in [1i64, key, key, -1] {
        bytes.extend(word.to_le_bytes());
    }
    state.set_buffer(0);
    state
        .read_buffer(|address, length| {
            bytes
                .get(address as usize..(address + length) as usize)
                .map(<[u8]>::to_vec)
        })
        .expect("read the draw buffer");
}

/// A failing case's origin: an `assertion-failed` panic at `site`.
fn failed_at(site: u32) -> BodyResult {
    BodyResult {
        status: 3,
        trapped: true,
        panic: Some(PanicInfo {
            category: "assertion-failed".into(),
            ..PanicInfo::default()
        }),
        frames: vec![(1, site)],
        us: 1,
        ..BodyResult::default()
    }
}

/// `std-testing.prop.reproduce`: a failure in a shared instance whose fresh
/// replay fails at another origin gets a second fresh replay; when the two
/// disagree, the property is reported nondeterministic, unshrunk and
/// unsaved. Every replay is fresh.
#[test]
fn fresh_replays_that_disagree_report_nondeterminism() {
    let owner = State::new(TestCase::default());
    let path = std::path::PathBuf::from(owner.temp_dir().unwrap()).join("regression");
    let (mut calls, mut count) = (Vec::new(), 0);
    let mut fake = Fake(|state: State, reuse: bool| {
        calls.push(reuse);
        count += 1;
        state.start(5, 20, 0)?.expect("plan");
        record(&state, 1);
        state.show("1");
        Ok(match count {
            1 => BodyResult::default(),
            site => failed_at(site),
        })
    });
    let case = TestCase {
        frames: "uu".into(),
        ..saving_to(&path, 10)
    };
    let mut results = Vec::new();
    execute_case(&case, &mut fake, Some(engine()), &mut |result| {
        results.push(result);
    })
    .unwrap();
    assert_eq!(calls, [false, true, false, false]);
    let message = results[0].failure.as_deref().expect("runner failure");
    assert!(
        message.contains("seed 11") && message.contains("nondeterministic"),
        "{message}"
    );
    assert!(!path.exists());
}

/// `std-testing.prop.origin.exhaustion`: a stack overflow's innermost frame
/// moves with the input, so its origin is the outermost frame inside the
/// property case (`p`): shrinking goes on through deeper or shallower
/// overflows from one body call site, but not into another site's.
#[test]
fn an_exhaustion_shrinks_by_its_outermost_body_frame() {
    let mut fake = Fake(|state: State, _: bool| {
        let encoded = encode(&state.start(1, 40, 0)?.expect("plan"));
        let mut decoder = Dec::new(encoded.done());
        assert_eq!(decoder.leb().expect("no example"), 0);
        decoder.zz().expect("seed");
        decoder.zz().expect("size");
        let draw = replayed(&mut decoder);
        record(&state, draw);
        state.show(&draw.to_string());
        if draw < 3 {
            return Ok(BodyResult::default());
        }
        let depth = u32::try_from(draw).expect("small");
        let mut frames: Vec<(u32, u32)> = (0..depth).map(|at| (0, 10 + at)).collect();
        // Inputs below 5 overflow through another call in the body.
        let site = if draw < 5 { 200 } else { 100 };
        frames.extend([(1, site), (2, 50), (3, 10)]);
        Ok(BodyResult {
            status: 3,
            trapped: true,
            panic: Some(PanicInfo {
                category: "stack-exhausted".into(),
                ..PanicInfo::default()
            }),
            frames,
            us: 1,
            ..BodyResult::default()
        })
    });
    let case = TestCase {
        frames: "uupu".into(),
        ..TestCase::default()
    };
    let mut results = Vec::new();
    execute_case(&case, &mut fake, Some(engine()), &mut |result| {
        results.push(result);
    })
    .expect("run");
    assert_eq!(results[0].input.as_deref(), Some("5"));
}

/// `std-testing.prop.outcome`: a status the draw buffer holds outranks an
/// ordinary failure, so a case discarded before it panicked is a discard;
/// a fatal failure outranks the status and reports as itself (Q9).
#[test]
fn a_status_outranks_an_ordinary_failure_but_not_a_fatal_one() {
    for (category, failed) in [("explicit-panic", false), ("heap-exhausted", true)] {
        let mut fake = Fake(|state: State, _: bool| {
            state.start(1, 0, 0)?.expect("plan");
            recorded(&state, 1, 1);
            Ok(BodyResult {
                status: 3,
                trapped: true,
                panic: Some(PanicInfo {
                    category: category.into(),
                    ..PanicInfo::default()
                }),
                us: 1,
                ..BodyResult::default()
            })
        });
        let mut results = Vec::new();
        execute_case(
            &TestCase::default(),
            &mut fake,
            Some(engine()),
            &mut |result| {
                results.push(result);
            },
        )
        .expect("run");
        assert_eq!(results[0].trapped, failed, "{category}");
    }
}

/// Runtime skipping stops fresh generation, reproduction and shrinking
/// immediately, without saving a regression or running another attempt.
#[test]
fn runtime_skip_stops_every_property_phase_without_more_attempts() {
    for (skip_at, different_origin) in [(0, false), (1, false), (2, false), (3, false), (3, true)] {
        let owner = State::new(TestCase::default());
        let path = std::path::PathBuf::from(owner.temp_dir().unwrap()).join("skipped-regression");
        let mut calls = 0;
        let mut fake = Fake(|state: State, _: bool| {
            let at = calls;
            calls += 1;
            state.start(5, 20, 0)?.expect("plan");
            record(&state, 9);
            state.show("9");
            if at == skip_at {
                state.skip("runtime reason".into());
                return Ok(BodyResult {
                    skipped: state.skipped(),
                    ended: state.ended(),
                    us: 1,
                    ..BodyResult::default()
                });
            }
            let mut result = if at == 0 {
                BodyResult::default()
            } else {
                failed_at(if different_origin && at == 2 { 2 } else { 1 })
            };
            result.us = 1;
            Ok(result)
        });
        let case = saving_to(&path, 0);
        let mut results = Vec::new();
        execute_case(&case, &mut fake, Some(engine()), &mut |result| {
            results.push(result);
        })
        .expect("run");
        assert_eq!(calls, skip_at + 1);
        assert_eq!(results.len(), 1);
        let result = &results[0];
        assert_eq!(result.skipped.as_deref(), Some("runtime reason"));
        assert_eq!(result.us, u64::try_from(calls).unwrap());
        assert_eq!(result.status, 0);
        assert!(!result.trapped);
        assert!(result.panic.is_none() && result.failure.is_none());
        assert!(!path.exists());
        owner.cleanup_body();
    }
}
