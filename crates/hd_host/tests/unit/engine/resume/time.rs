//! Durable time through the host: a resumed run's `monotonic()` goes on
//! from the run's start, counting the time it was stopped, and its time
//! limit counts only what runs past the replay. The engine's own tests
//! move a test clock; these check the host serves what it computes
//! (`cli.resume.time.monotonic`, `cli.resume.time-limit.live`).

use std::time::Duration;

use hd_run::Outcome;
use hd_run::durable::{Probe, op, read_exact, tag};

use super::{Ran, build, fresh, run, run_in};
use crate::engine::journaled::{Journal, Kind, of, replaying};

const HOUR: Duration = Duration::from_secs(3600);

/// Resumes `journal` after the run was `stopped` for that long, under the time
/// limit `wall_ms`: the run, and whether it still replayed at its end.
fn resume_after(
    wasm: &[u8],
    journal: &Journal,
    stopped: Duration,
    wall_ms: Option<u64>,
) -> (Ran, bool) {
    let (ran, _, replaying) = run_in(wasm, journal.resume(stopped), None, wall_ms);
    (ran, replaying)
}

/// How many `monotonic` readings `journal` records.
fn readings(journal: &Journal) -> usize {
    let rows = journal.rows();
    let results = of(&rows, Kind::Result);
    results.filter(|row| row.name == "monotonic").count()
}

#[test]
fn a_resumed_runs_monotonic_time_counts_the_hour_it_was_stopped() {
    let wasm = build(include_str!("monotonic.hd"));
    let (whole, journal) = run(&wasm, fresh(usize::MAX, false));
    assert_eq!(whole.end, Ok(Outcome::Exit(0)), "{}", whole.err);
    assert_eq!(whole.out, "0 0\ntrue\n");
    let rows = journal.rows().len();
    for k in 1..rows {
        let (_, cut) = run(&wasm, fresh(k, false));
        let recorded = readings(&cut);
        // The hour falls between the last recorded reading and the first
        // live one.
        let (second, _) = resume_after(&wasm, &cut, HOUR, None);
        assert_eq!(second.end, Ok(Outcome::Exit(0)), "row {k}: {}", second.err);
        let hours = match recorded {
            1 => "1 0",
            2 => "0 1",
            _ => "0 0",
        };
        assert_eq!(second.out, format!("{hours}\ntrue\n"), "row {k}");
    }
}

#[test]
fn a_resumes_time_limit_counts_from_the_end_of_its_replay() {
    let wasm = build(include_str!("monotonic.hd"));
    let (_, cut) = run(&wasm, fresh(7, false));
    // A limit already spent when the replay starts: the replay still
    // ends, and the limit stops the first live work.
    let (second, replaying) = resume_after(&wasm, &cut, Duration::ZERO, Some(0));
    assert!(!replaying, "the replay ended: {}", second.err);
    assert!(
        matches!(&second.end, Ok(Outcome::Panic { .. })),
        "{}",
        second.err
    );
    assert!(second.err.contains("panic: time-limit"), "{}", second.err);
}

/// A real Wasm start executes before the runtime wraps the instance in its
/// durable engine. The scalar start import checks the host deadline without
/// needing the exchange buffer, which is attached after instantiation.
fn start_before_live_call() -> Vec<u8> {
    use wasm_encoder::{
        CodeSection, EntityType, ExportKind, ExportSection, Function, FunctionSection,
        ImportSection, Instruction as I, Module, StartSection, TypeSection, ValType,
    };
    let mut types = TypeSection::new();
    types.ty().function([], [ValType::I32]);
    types
        .ty()
        .function([ValType::I64], [ValType::I32, ValType::I32]);
    types.ty().function([], []);
    types.ty().function([ValType::I32], [ValType::I32]);
    types.ty().function([], [ValType::I64]);
    let mut imports = ImportSection::new();
    imports.import("hd:rt", "path_is_windows", EntityType::Function(0));
    imports.import("hd:Clock", "sleep.start", EntityType::Function(1));
    imports.import("hd:rt", "hash_seed", EntityType::Function(4));
    let mut functions = FunctionSection::new();
    functions.function(2).function(2).function(3);
    let mut exports = ExportSection::new();
    exports.export("hd.init", ExportKind::Func, 4);
    exports.export("hd.poll", ExportKind::Func, 5);
    let mut start = Function::new([]);
    start
        .instruction(&I::Call(0))
        .instruction(&I::Drop)
        .instruction(&I::End);
    let mut init = Function::new([]);
    init.instruction(&I::Call(2))
        .instruction(&I::Drop)
        .instruction(&I::I64Const(0))
        .instruction(&I::Call(1))
        .instruction(&I::Drop)
        .instruction(&I::Drop)
        .instruction(&I::End);
    let mut poll = Function::new([]);
    poll.instruction(&I::I32Const(0)).instruction(&I::End);
    let mut code = CodeSection::new();
    code.function(&start).function(&init).function(&poll);
    let mut module = Module::new();
    module
        .section(&types)
        .section(&imports)
        .section(&functions)
        .section(&exports)
        .section(&StartSection { function_index: 3 })
        .section(&code);
    module.finish()
}

/// A scalar fact needs no probe.
struct NoProbe;

impl Probe for NoProbe {
    fn probe(&mut self, module: &str, name: &str, _: &[u8]) -> std::io::Result<Vec<u8>> {
        unreachable!("`{module}` `{name}`")
    }
}

#[test]
fn a_resumed_deadline_is_unarmed_during_wasm_instantiation() {
    // A completed scalar fact keeps a real replay pending through Wasm
    // instantiation. It has no unfinished call or repair that could consume
    // the row: only hd.init's hash_seed import can finish this replay.
    let recorded = fresh(usize::MAX, false);
    {
        let mut engine = recorded.engine.lock().unwrap();
        let (site, reply) = engine
            .before(
                2,
                "hd:rt",
                "hash_seed",
                tag::PART_CALL,
                None,
                b"",
                &mut NoProbe,
            )
            .unwrap()
            .expect("hash_seed is recorded");
        let ticket = read_exact(&reply, |r| {
            let _replaying = r.u8();
            assert_eq!(r.u8(), tag::BEFORE_DISPATCH);
            Ok(r.u64())
        })
        .unwrap();
        // The scalar zero in LEB format.
        engine
            .tell_op(op::AFTER, |w| {
                engine.put_call(w, site, tag::PART_CALL, None);
                w.u64(ticket);
                w.u8(0);
            })
            .unwrap();
    }
    let journal = recorded.journal();
    drop(recorded);
    let resumed = journal.resume(Duration::ZERO);
    assert!(
        replaying(&resumed.engine),
        "a nonempty replay starts pending"
    );
    let (ran, _, replaying) = run_in(&start_before_live_call(), resumed, None, Some(0));
    // If an epoch fires after serving the final row, it is a legitimate
    // live timeout. No newly recorded live import is required to precede it.
    assert!(
        !replaying,
        "instantiation finished and the live call ended replay: {}",
        ran.err
    );
    assert!(matches!(&ran.end, Ok(Outcome::Panic { .. })), "{}", ran.err);
    assert!(ran.err.contains("panic: time-limit"), "{}", ran.err);
}
