//! The wasmtime session: inputs the driver builds with `Goal::ReplInput`
//! run one after another. Each input's build is one linear module of the
//! session's inputs (`pkg.emit.entry.Entry.Inputs`), and the session
//! replays the earlier inputs from its journal before it runs the new one.
//!
//! These look at what a session records and at its checkpoints. What its
//! inputs show and keep is `crates/hd_command/tests/command/tests/session.hd`
//! and the session cases of `spec/conformance/cli`.

use std::collections::BTreeMap;

use hd_run::journal::End;
use hd_run::{HostSetup, Outcome};

use hd_run_wasmtime::internals::{SessionExt, Shared, WasmtimeInstanceExt};
use hd_run_wasmtime::{EngineConfig, HostIo, Ran, WasmtimeEngine, WasmtimeSession, thread_stack};

#[path = "session_parity_tests.rs"]
mod parity;

/// A session's standard output and error, read after each input.
pub(crate) struct Streams {
    pub(crate) out: Shared,
    pub(crate) err: Shared,
}

/// Runs `body` with a new session, on a thread with the stack it needs.
pub(crate) fn with_session(body: impl FnOnce(&mut WasmtimeSession, &Streams) + Send) {
    let config = EngineConfig::default();
    let result = std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(thread_stack(&config))
            .spawn_scoped(scope, move || {
                let engine = WasmtimeEngine::new(config).expect("engine");
                let streams = Streams {
                    out: Shared::default(),
                    err: Shared::default(),
                };
                let io = HostIo {
                    out: Box::new(streams.out.clone()),
                    err: Box::new(streams.err.clone()),
                    input: None,
                };
                let setup = HostSetup {
                    grants: hd_run::Grants::default(),
                    limits: hd_run::Limits::default(),
                    args: Vec::new(),
                    program: String::new(),
                };
                let mut session = engine.session(&setup, io).expect("session");
                // Tear down the session normally before resuming a failed
                // assertion on the test thread, rather than unwinding through
                // the engine and its host runtime.
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    body(&mut session, &streams);
                }))
            })
            .expect("spawn")
            .join()
            .expect("the session thread")
    });
    if let Err(panic) = result {
        std::panic::resume_unwind(panic);
    }
}

/// The inputs the session keeps, as the `repl#N` files of the next build,
/// and the session they run in.
pub(crate) struct Repl<'s> {
    pub(crate) session: &'s mut WasmtimeSession,
    /// The std every build of the session uses.
    std: &'s hd_driver::StandardLibrary,
    files: hd_project::MemorySources,
    next: u32,
    /// The text of each input the session keeps, and whether it ended
    /// with status 0, so later inputs see it.
    kept: BTreeMap<u32, (String, bool)>,
    /// The build cache every build of the session shares.
    store: hd_cache::OverlayStore<'static>,
    /// What the session's linked modules hold, for the next build.
    metadata: hd_driver::Session,
}

impl Repl<'_> {
    /// Builds the next input over the kept ones and runs it.
    pub(crate) fn input(&mut self, text: &str) -> Outcome {
        let built = self.build(text);
        self.run(built)
    }

    /// Builds `text` as the next input, then runs it while another thread
    /// stops it `ms` milliseconds after it starts.
    fn input_stopped_after(
        &mut self,
        text: &str,
        stopper: &hd_run_wasmtime::Stopper,
        ms: u64,
    ) -> Outcome {
        let built = self.build(text);
        let stopper = stopper.clone();
        let handle = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(ms));
            stopper.stop();
        });
        let outcome = self.run(built);
        handle.join().expect("the stopping thread");
        outcome
    }

    /// Builds `text` as the next input, then runs it while another thread
    /// stops it once it waits on the host. A stop that came earlier, while
    /// Wasm runs, would stop the input rather than cancel it.
    fn input_stopped_waiting(&mut self, text: &str, stopper: &hd_run_wasmtime::Stopper) -> Outcome {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        let built = self.build(text);
        let stopper = stopper.clone();
        let ended = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&ended);
        let handle = std::thread::spawn(move || {
            while !seen.load(Ordering::SeqCst) {
                if stopper.waiting() {
                    stopper.stop();
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        });
        let outcome = self.run(built);
        ended.store(true, Ordering::SeqCst);
        handle.join().expect("the stopping thread");
        outcome
    }

    /// The numbers of the kept inputs that did not end with status 0.
    fn failed(&self) -> Vec<u32> {
        self.kept
            .iter()
            .filter(|(_, (_, joined))| !joined)
            .map(|(n, _)| *n)
            .collect()
    }

    /// Builds the next input over the kept ones: its number, text and the
    /// session program.
    fn build(&mut self, text: &str) -> Built {
        self.next += 1;
        let n = self.next;
        let file = hd_project::repl_file(n);
        self.files.insert(&file, text);
        let mut out = build_linked_host(
            &hd_driver::Host::serial(self.std, &self.files, &self.store),
            &self.metadata,
            &self.failed(),
            (n, n),
        );
        assert!(out.diags.is_empty(), "{file}: {}", out.render());
        Built {
            number: n,
            source: text.to_owned(),
            wasm: out.wasm.expect("a module"),
            added: out.session_added.take(),
        }
    }

    /// Runs a built input after replaying the kept ones. One that ends
    /// with status 0 joins the session; one that ends otherwise stays for
    /// later replays, hidden; a stopped or cancelled one is dropped.
    fn run(&mut self, built: Built) -> Outcome {
        let mut sources: Vec<(u32, &str)> = self
            .kept
            .iter()
            .map(|(n, (text, _))| (*n, text.as_str()))
            .collect();
        sources.push((built.number, &built.source));
        let ran = self
            .session
            .run(&built.wasm, &sources, Some(built.number))
            .expect("the input runs");
        assert!(ran.dropped.is_empty(), "{ran:?}");
        self.forget(&ran);
        let (outcome, end) = ran.live.expect("the input ran");
        if matches!(end, End::Stopped | End::Cancelled) {
            self.files
                .retain(|p| p != hd_project::repl_file(built.number));
        } else {
            self.metadata.add(built.added.expect("linked metadata"));
            self.kept
                .insert(built.number, (built.source, end == End::Exit(0)));
        }
        outcome
    }

    /// Forgets the inputs a run skipped or dropped.
    fn forget(&mut self, ran: &Ran) {
        for n in ran.skipped.iter().chain(&ran.dropped) {
            self.kept.remove(n);
            let file = hd_project::repl_file(*n);
            self.files.retain(|p| p != file);
        }
    }

    /// Rebuilds the session from its journal over the kept inputs into a
    /// new linked base, as `:reload` does, and forgets the inputs it
    /// skipped or dropped. After a drop it rebuilds the kept ones again.
    fn rebuild(&mut self) -> Ran {
        let last = *self.kept.keys().last().expect("an input");
        let start = hd_driver::Session::linked();
        let mut out = build_linked_input(&self.files, &self.store, &start, &self.failed(), last);
        assert!(out.diags.is_empty(), "{}", out.render());
        let wasm = out.wasm.expect("a module");
        let sources: Vec<(u32, &str)> = self
            .kept
            .iter()
            .map(|(n, (text, _))| (*n, text.as_str()))
            .collect();
        let ran = self
            .session
            .run(&wasm, &sources, None)
            .expect("the session rebuilds");
        self.forget(&ran);
        if ran.dropped.is_empty() {
            self.metadata = start;
            self.metadata
                .add(out.session_added.take().expect("linked metadata"));
        } else if !self.kept.is_empty() {
            self.rebuild();
        }
        ran
    }
}

/// An input built for a session: its number, text and the session program.
struct Built {
    number: u32,
    source: String,
    wasm: Vec<u8>,
    added: Option<hd_driver::Session>,
}

pub(crate) fn repl(session: &mut WasmtimeSession) -> Repl<'_> {
    Repl {
        session,
        std: hd_testkit::std_library(),
        files: hd_project::MemorySources::default(),
        next: 0,
        kept: BTreeMap::new(),
        store: hd_testkit::warm_std_store(),
        metadata: hd_driver::Session::linked(),
    }
}

pub(crate) fn text(stream: &Shared) -> String {
    String::from_utf8(stream.take()).expect("UTF-8")
}

/// The journal's rows, decoded, as kind and method: what a test compares.
fn journal_shape(session: &WasmtimeSession) -> Vec<String> {
    use hd_run::journal::Event;
    let (rows, valid) = hd_run::journal::read(session.journal().expect("recording"));
    assert_eq!(valid, session.journal().expect("recording").len());
    hd_run::journal::decode(&rows)
        .expect("the rows decode")
        .iter()
        .map(|event| match event {
            Event::Header { .. } => "header".to_owned(),
            Event::Input { number, .. } => format!("input {number}"),
            Event::Call { module, name, .. } => format!("call {module} {name}"),
            Event::Finish { .. } => "finish".to_owned(),
            Event::Wake { .. } => "wake".to_owned(),
            Event::Block { .. } => "block".to_owned(),
            Event::Abort { .. } => "abort".to_owned(),
            Event::Cancel { .. } => "cancel".to_owned(),
            Event::End(end) => format!("end {end:?}"),
        })
        .collect()
}

/// The session's journal holds a row per host call of each input, between
/// the input's `Input` and `End` rows, in the order they happened: its
/// clock reading, the handle a sleep waits on, woken and then finished,
/// its text and newline writes, then its panic report.
#[test]
fn a_session_journal_records_each_input_s_host_calls_in_order() {
    use hd_run::journal::{Event, Request, Value};
    use hd_run_wasmtime::internals::{
        abi::Timestamp,
        codec::{Dec, Wire},
    };
    let inputs = [
        include_str!(
            "programs/repl/a_session_journal_records_each_input_s_host_calls_in_order_input_1.hd"
        ),
        include_str!(
            "programs/repl/a_session_journal_records_each_input_s_host_calls_in_order_input_2.hd"
        ),
        include_str!(
            "programs/repl/a_session_journal_records_each_input_s_host_calls_in_order_input_3.hd"
        ),
        include_str!(
            "programs/repl/a_session_journal_records_each_input_s_host_calls_in_order_input_4.hd"
        ),
        include_str!(
            "programs/repl/a_session_journal_records_each_input_s_host_calls_in_order_input_5.hd"
        ),
    ];
    with_session(|session, io| {
        let mut repl = repl(session);
        let before = std::time::SystemTime::now();
        for input in &inputs[..4] {
            assert_eq!(repl.input(input), Outcome::Exit(0), "{}", text(&io.err));
        }
        assert!(matches!(repl.input(inputs[4]), Outcome::Panic { .. }));
        assert_eq!(text(&io.out), "hi\n");
        let error_output = text(&io.err);
        assert_eq!(
            error_output,
            "panic: index-out-of-bounds: list index out of bounds\n"
        );
        // A console write is one call that never suspends.
        let write: &[&str] = &["call hd:Console write_sync"];
        let mut want = vec![
            "header",
            "input 1",
            "end Exit(0)",
            "input 2",
            "call hd:Clock now",
            "end Exit(0)",
            "input 3",
            "call hd:Clock sleep.start",
            "wake",
            "finish",
            "end Exit(0)",
            "input 4",
        ];
        // println writes its Display text and newline in one synchronous call.
        want.extend_from_slice(write);
        want.extend([
            "end Exit(0)",
            "input 5",
            "call hd:rt panic",
            // std List.index panics with two literals: their report, then a newline.
            "call hd:rt stderr",
            "call hd:rt stderr",
            "end Trapped",
        ]);
        assert_eq!(journal_shape(repl.session), want);
        let (rows, _) = hd_run::journal::read(repl.session.journal().expect("recording"));
        let events = hd_run::journal::decode(&rows).expect("the rows decode");
        let Event::Input { number, source, .. } = &events[3] else {
            panic!("{:?}", events[3]);
        };
        assert_eq!(
            (*number, *source),
            (2, hd_base::hash128(inputs[1].as_bytes()).0)
        );
        let since = |t: std::time::SystemTime| {
            t.duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |delta| delta.as_nanos())
        };
        let Event::Call {
            request,
            value: Value::Int(length),
            result: Some(bytes),
            ..
        } = &events[4]
        else {
            panic!("{:?}", events[4]);
        };
        assert_eq!(request, &Request::Args(Vec::new()));
        assert_eq!(usize::try_from(*length).ok(), Some(bytes.len()));
        assert!(Timestamp::dec(&mut Dec::new(bytes)).is_ok_and(|stamp| {
            let total = i128::from(stamp.seconds) * 1_000_000_000 + i128::from(stamp.nanos);
            stamp.nanos < 1_000_000_000
                && u128::try_from(total).is_ok_and(|value| {
                    (since(before)..=since(std::time::SystemTime::now())).contains(&value)
                })
        }));
        let Event::Call {
            value: Value::Pair(1, handle),
            ..
        } = &events[7]
        else {
            panic!("{:?}", events[7]);
        };
        let handle = u32::try_from(*handle).expect("a handle");
        assert!(matches!(&events[8], Event::Wake { handles, .. } if handles == &[handle]));
        assert!(matches!(&events[9], Event::Finish { handle: h, .. } if *h == handle));
        // `println("hi")` records one request containing the whole line.
        let Event::Call { request, .. } = &events[12] else {
            panic!("{:?}", events[12]);
        };
        assert_eq!(request, &Request::Args(vec![3, b'h', b'i', b'\n']));
        // The panic stub follows the line write; its report uses two stderr calls.
        let panic_at = 14 + write.len();
        assert!(matches!(
            &events[panic_at],
            Event::Call { request: Request::Args(args), .. } if args.is_empty()
        ));
        // std's panic has two literals, so its whole report is one.
        for (offset, chunk) in [
            b"index-out-of-bounds: list index out of bounds".as_slice(),
            b"\n".as_slice(),
        ]
        .into_iter()
        .enumerate()
        {
            let mut expected = vec![u8::try_from(chunk.len()).expect("short chunk")];
            expected.extend_from_slice(chunk);
            let Event::Call { request, .. } = &events[panic_at + 1 + offset] else {
                panic!("the panic chunk is a host call");
            };
            // The journal stores long arguments as length/digest, short ones inline.
            assert_eq!(request, &Request::of(&expected), "panic chunk {offset}");
        }
    });
}

/// A clock reading costs one `Call` row: kind, index, length, method,
/// request length, reply tag, the value, and the checksum. `now` is
/// milliseconds since 1970; `monotonic` is milliseconds since the host
/// started. Either reading fits in one to ten bytes of unsigned LEB128.
#[test]
fn a_clock_reading_costs_one_small_row() {
    with_session(|session, io| {
        let mut repl = repl(session);
        let inputs = [
            "use std.time.{now, Clock, Instant}\n",
            include_str!("programs/repl/a_clock_reading_costs_one_small_row_1.hd"),
            include_str!("programs/repl/a_clock_reading_costs_one_small_row_2.hd"),
            include_str!("programs/repl/a_clock_reading_costs_one_small_row_3.hd"),
        ];
        for input in inputs {
            assert_eq!(repl.input(input), Outcome::Exit(0), "{}", text(&io.err));
        }
        let (rows, _) = hd_run::journal::read(repl.session.journal().expect("recording"));
        let framed = |row: &hd_run::journal::Row| {
            let mut bytes = Vec::new();
            hd_run::journal::append(&mut bytes, row);
            bytes.len()
        };
        let calls: Vec<usize> = rows
            .iter()
            .filter(|r| r.kind == hd_run::journal::RowKind::Call)
            .map(framed)
            .collect();
        println!("clock rows, the first naming its method: {calls:?}");
        // The second of each pair names no method.
        assert_eq!(calls.len(), 4, "{calls:?}");
        let overhead = 1 + 1 + 1 + (1 + 1 + 1) + 4;
        for call in [calls[1], calls[3]] {
            // A buffered reply adds its scalar byte length and payload length.
            // Timestamp/Instant contain at most 10 i64 + 5 u32 LEB bytes.
            assert!(
                (overhead + 2 + 2..=overhead + 2 + 10 + 5).contains(&call),
                "{calls:?}"
            );
        }
    });
}

/// `hd run` on wasmtime records no journal: only a session does.
#[test]
fn a_program_run_records_no_journal() {
    use hd_run::Instance;
    let main = include_str!("programs/repl/a_program_run_records_no_journal.hd");
    let mut src = hd_project::MemorySources::default();
    src.insert("main.hd", main);
    let store = hd_testkit::warm_std_store();
    let host = hd_testkit::serial_host(&src, &store);
    let goal = hd_driver::Goal::Program {
        entry: "main".into(),
    };
    let out = hd_driver::build_packages(&host, "app", &hd_driver::Packages::default(), &goal);
    assert!(out.diags.is_empty(), "{}", out.render());
    let wasm = out.wasm.expect("a module");
    let config = EngineConfig::default();
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(thread_stack(&config))
            .spawn_scoped(scope, move || {
                let engine = WasmtimeEngine::new(config).expect("engine");
                let module = engine
                    .load(&wasm, &hd_cache::MemoryStore::default())
                    .expect("loads");
                let out = Shared::default();
                let io = HostIo {
                    out: Box::new(out.clone()),
                    err: Box::new(std::io::sink()),
                    input: None,
                };
                let setup = HostSetup {
                    grants: hd_run::Grants::default(),
                    limits: hd_run::Limits::default(),
                    args: Vec::new(),
                    program: "main".into(),
                };
                let mut run = engine.instantiate_with(&module, &setup, io).expect("runs");
                assert_eq!(run.init(), Outcome::Exit(0));
                assert_eq!(hd_run::drive(&mut run, usize::MAX), Outcome::Exit(0));
                assert_eq!(text(&out), "true\n");
                assert!(run.host().journal.is_none());
            })
            .expect("spawn")
            .join()
            .expect("the run thread");
    });
}

/// The `Input` rows of the session's journal, by number.
fn journal_inputs(session: &WasmtimeSession) -> Vec<u32> {
    let record = hd_run::replay::recorded(session.journal().expect("recording")).expect("reads");
    record.inputs.iter().map(|i| i.number).collect()
}

/// `cli.repl.rebuild.stopped` and `.prefix`: the run of the next input
/// skips a stopped and a cancelled input, so the stopped input's change to
/// `kept` is lost. A rebuild whose input 6 is no longer the text the
/// session ran drops it with every later input. Input 6 ran before, so
/// the rebuild starts again to undo its change too.
#[test]
fn a_rebuild_skips_stopped_inputs_and_drops_from_the_first_divergence() {
    with_session(|session, io| {
        let stopper = session.stopper();
        let mut repl = repl(session);
        for input in ["use std.time.{sleep, Duration}\n", "let kept = 7\n"] {
            assert_eq!(repl.input(input), Outcome::Exit(0), "{}", text(&io.err));
        }
        assert_eq!(
            repl.input_stopped_after(include_str!("programs/repl/a_rebuild_skips_stopped_inputs_and_drops_from_the_first_divergence_1.hd"), &stopper, 300),
            Outcome::Stopped
        );
        assert_eq!(
            repl.input_stopped_waiting("sleep!(Duration.seconds(+30))\n", &stopper),
            Outcome::Stopped
        );
        assert_eq!(text(&io.err), "stopped\ncancelled\n");
        let built = repl.build("1 + 1\n");
        let mut sources: Vec<(u32, &str)> = repl
            .kept
            .iter()
            .map(|(n, (t, _))| (*n, t.as_str()))
            .collect();
        sources.push((built.number, &built.source));
        let ran = repl
            .session
            .run(&built.wasm, &sources, Some(built.number))
            .expect("runs");
        // Input 4's own run skipped input 3 already.
        assert_eq!((ran.kept, ran.skipped), (vec![1, 2], vec![4]));
        repl.metadata.add(built.added.expect("linked metadata"));
        repl.kept.insert(built.number, (built.source, true));
        for input in [
            include_str!(
                "programs/repl/a_rebuild_skips_stopped_inputs_and_drops_from_the_first_divergence_2.hd"
            ),
            "2 + 2\n",
        ] {
            assert_eq!(repl.input(input), Outcome::Exit(0), "{}", text(&io.err));
        }
        assert_eq!(text(&io.out), "2 : usize\n8\n4 : usize\n");
        assert_eq!(text(&io.err), "");
        let changed = include_str!(
            "programs/repl/a_rebuild_skips_stopped_inputs_and_drops_from_the_first_divergence_3.hd"
        );
        repl.files.insert(&hd_project::repl_file(6), changed);
        repl.kept.insert(6, (changed.to_owned(), true));
        let rebuilt = repl.rebuild();
        assert_eq!(rebuilt.kept, [1, 2, 5]);
        assert!(rebuilt.skipped.is_empty());
        assert_eq!(rebuilt.dropped, [6, 7]);
        assert_eq!(
            rebuilt.reason.as_deref(),
            Some("input 6 is not the text the session ran")
        );
        assert_eq!(text(&io.err), "");
        assert_eq!(text(&io.out), "");
        assert_eq!(repl.input("kept\n"), Outcome::Exit(0));
        assert_eq!(text(&io.out), "7 : usize\n");
        assert_eq!(journal_inputs(repl.session), [1, 2, 5, 8]);
    });
}

/// The runtime's inits run in the session's base alone, so a constant of
/// theirs that a later input is the first to read is stored by that input.
/// std has such a constant only while no base code reads it, so this std
/// gets one, `std.rt.memory`'s `PROBE`, and a module that reads it.
#[test]
fn a_later_input_first_reads_a_runtime_constant() {
    let mut sources = hd_testkit::std_sources();
    let memory = [
        &*hd_project::SourceSet::text(&sources, "rt/memory.hd").expect("std.rt.memory"),
        include_str!("programs/repl/a_later_input_first_reads_a_runtime_constant_memory.hd"),
    ]
    .concat();
    sources.insert("rt/memory.hd", &memory);
    let root = hd_project::SourceSet::text(&sources, "mod.hd").expect("std's root module");
    let root = root.replace("    validate,\n", "    validate,\n    session_probe,\n");
    sources.insert("mod.hd", &root);
    sources.insert(
        "session_probe.hd",
        include_str!("programs/repl/a_later_input_first_reads_a_runtime_constant_std.hd"),
    );
    let std = hd_driver::StandardLibrary::new(
        std::sync::Arc::new(sources),
        hd_base::hash128(memory.as_bytes()),
    );
    with_session(|session, io| {
        let mut repl = repl(session);
        repl.std = &std;
        assert_eq!(repl.input("+0\n"), Outcome::Exit(0), "{}", text(&io.err));
        text(&io.out);
        let read = include_str!("programs/repl/a_later_input_first_reads_a_runtime_constant.hd");
        assert_eq!(repl.input(read), Outcome::Exit(0), "{}", text(&io.err));
        assert_eq!(text(&io.out), "70000\n");
    });
}

fn build_linked_input(
    files: &hd_project::MemorySources,
    store: &dyn hd_cache::CacheStore,
    metadata: &hd_driver::Session,
    failed: &[u32],
    number: u32,
) -> hd_driver::Output {
    build_linked_host(
        &hd_testkit::serial_host(files, store),
        metadata,
        failed,
        (1, number),
    )
}

/// Builds the inputs `from` to `number` on `host`, whose std the build uses.
/// `hd repl` builds the next input alone, `from` itself: `metadata` says which
/// earlier ones it reaches, so a build does not grow with the session.
fn build_linked_host(
    host: &hd_driver::Host<'_>,
    metadata: &hd_driver::Session,
    failed: &[u32],
    (from, number): (u32, u32),
) -> hd_driver::Output {
    hd_driver::build_packages(
        host,
        "app",
        &hd_driver::Packages {
            build_profile: hd_driver::BuildProfile::Checked,
            target: hd_base::EngineTarget::Wasmtime,
            session: Some(metadata),
            failed_inputs: failed,
            inputs_from: Some(from),
            ..hd_driver::Packages::default()
        },
        &hd_driver::Goal::ReplInput { input: number },
    )
}

#[test]
fn linked_checkpoints_restore_aliases_and_replay_only_the_active_tail() {
    for cap in [1024, 20_000, 1_000_000] {
        with_session(move |session, io| {
            session.set_journal_cap(cap);
            let store = hd_testkit::warm_std_store();
            let mut files = hd_project::MemorySources::default();
            let mut metadata = hd_driver::Session::linked();
            let mut sources = Vec::new();
            for number in 1..=12 {
                let source = if number == 1 {
                    include_str!("programs/repl/linked_checkpoints_restore_aliases_and_replay_only_the_active_tail.hd").to_owned()
                } else {
                    include_str!("programs/repl/linked_checkpoints_restore_aliases_and_replay_only_the_active_tail_next.hd")
                        .replace("EXPECTED", &(number - 1).to_string())
                };
                files.insert(&hd_project::repl_file(number), &source);
                sources.push((number, source));
                let mut out = build_linked_input(&files, &store, &metadata, &[], number);
                assert!(!out.diags.has_errors(), "{}", out.render());
                let wasm = out.wasm.take().expect("linked module");
                let texts: Vec<_> = sources
                    .iter()
                    .map(|(n, text)| (*n, text.as_str()))
                    .collect();
                let ran = session.run(&wasm, &texts, Some(number)).expect("append");
                assert_eq!(
                    ran.live,
                    Some((Outcome::Exit(0), End::Exit(0))),
                    "{}",
                    text(&io.err)
                );
                assert_eq!(session.host_calls(), u64::from(number - 1));
                metadata.add(out.session_added.take().expect("linked metadata"));
                if matches!(number, 1 | 6 | 12) {
                    let journal = session.journal().expect("history").to_vec();
                    let calls = session.host_calls();
                    let restored = session
                        .run(&wasm, &texts, None)
                        .expect("same-provider restore");
                    assert_eq!(restored.kept, (1..=number).collect::<Vec<_>>());
                    assert_eq!(session.host_calls(), calls, "restore repeated an effect");
                    assert_eq!(session.journal(), Some(journal.as_slice()));
                    assert_eq!(text(&io.err), "");
                }
            }
            let texts: Vec<_> = sources
                .iter()
                .map(|(n, text)| (*n, text.as_str()))
                .collect();
            let whole = build_linked_input(&files, &store, &hd_driver::Session::linked(), &[], 12);
            assert!(!whole.diags.has_errors(), "{}", whole.render());
            let calls = session.host_calls();
            let rebuilt = session
                .run(whole.wasm.as_ref().unwrap(), &texts, None)
                .expect("historical rebuild");
            assert_eq!(rebuilt.kept, (1..=12).collect::<Vec<_>>());
            assert_eq!(
                session.host_calls(),
                calls,
                "archived history repeated an effect"
            );
            assert_eq!(
                hd_run::replay::recorded(session.journal().unwrap())
                    .unwrap()
                    .inputs
                    .len(),
                12
            );
            assert_eq!(text(&io.out), "");
            assert_eq!(text(&io.err), "");
        });
    }
}

#[test]
fn linked_cancelled_input_rolls_back_before_the_next_extension() {
    for cap in [1, 1_000_000] {
        with_session(move |session, io| {
            session.set_journal_cap(cap);
            let store = hd_testkit::warm_std_store();
            let mut files = hd_project::MemorySources::default();
            let mut metadata = hd_driver::Session::linked();
            let first = include_str!(
                "programs/repl/linked_cancelled_input_rolls_back_before_the_next_extension_1.hd"
            );
            files.insert(&hd_project::repl_file(1), first);
            let mut out = build_linked_input(&files, &store, &metadata, &[], 1);
            assert!(!out.diags.has_errors(), "{}", out.render());
            assert_eq!(
                session
                    .run(out.wasm.as_ref().unwrap(), &[(1, first)], Some(1))
                    .unwrap()
                    .live,
                Some((Outcome::Exit(0), End::Exit(0)))
            );
            metadata.add(out.session_added.take().unwrap());
            let cancelled = include_str!(
                "programs/repl/linked_cancelled_input_rolls_back_before_the_next_extension_2.hd"
            );
            files.insert(&hd_project::repl_file(2), cancelled);
            let out = build_linked_input(&files, &store, &metadata, &[], 2);
            assert!(!out.diags.has_errors(), "{}", out.render());
            let stopper = session.stopper();
            let stopping = std::thread::spawn(move || {
                let limit = std::time::Instant::now() + std::time::Duration::from_secs(5);
                while !stopper.waiting() && std::time::Instant::now() < limit {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                stopper.stop();
            });
            let ran = session
                .run(
                    out.wasm.as_ref().unwrap(),
                    &[(1, first), (2, cancelled)],
                    Some(2),
                )
                .unwrap();
            stopping.join().unwrap();
            assert_eq!(ran.live.as_ref().map(|(_, end)| end), Some(&End::Cancelled));
            assert_eq!(text(&io.err), "cancelled\n");
            let calls = session.host_calls();
            files.retain(|path| path != hd_project::repl_file(2));
            let next = include_str!(
                "programs/repl/linked_cancelled_input_rolls_back_before_the_next_extension_3.hd"
            );
            files.insert(&hd_project::repl_file(3), next);
            let out = build_linked_input(&files, &store, &metadata, &[], 3);
            assert!(!out.diags.has_errors(), "{}", out.render());
            let ran = session
                .run(
                    out.wasm.as_ref().unwrap(),
                    &[(1, first), (3, next)],
                    Some(3),
                )
                .unwrap();
            assert_eq!(ran.skipped, [2]);
            assert_eq!(
                ran.live,
                Some((Outcome::Exit(0), End::Exit(0))),
                "{}",
                text(&io.err)
            );
            assert_eq!(session.host_calls(), calls, "rollback repeated a host call");
            assert!(!session.pending());
            assert_eq!(text(&io.err), "");
        });
    }
}

#[test]
fn linked_panic_retains_escaped_closure_code_across_a_checkpoint() {
    for cap in [1, 1_000_000] {
        with_session(move |session, io| {
            session.set_journal_cap(cap);
            let store = hd_testkit::warm_std_store();
            let mut files = hd_project::MemorySources::default();
            let mut metadata = hd_driver::Session::linked();
            let inputs = [
                "let mut kept: fn() -> usize = fn() -> usize: 1\n",
                include_str!(
                    "programs/repl/linked_panic_retains_escaped_closure_code_across_a_checkpoint_1.hd"
                ),
                include_str!(
                    "programs/repl/linked_panic_retains_escaped_closure_code_across_a_checkpoint_2.hd"
                ),
            ];
            let mut sources = Vec::new();
            for (offset, source) in inputs.iter().enumerate() {
                let number = u32::try_from(offset + 1).unwrap();
                files.insert(&hd_project::repl_file(number), source);
                sources.push((number, *source));
                let failed: &[u32] = if number == 3 { &[2] } else { &[] };
                let mut out = build_linked_input(&files, &store, &metadata, failed, number);
                assert!(!out.diags.has_errors(), "{}", out.render());
                let wasm = out.wasm.take().unwrap();
                let ran = session.run(&wasm, &sources, Some(number)).unwrap();
                let status = if number == 2 { 3 } else { 0 };
                assert_eq!(
                    ran.live.as_ref().map(|(outcome, _)| outcome.status()),
                    Some(status),
                    "{}",
                    text(&io.err)
                );
                metadata.add(out.session_added.take().unwrap());
                let first_error = text(&io.err);
                if number == 2 {
                    assert!(first_error.contains("retained code"), "{first_error}");
                }
                let calls = session.host_calls();
                session
                    .run(&wasm, &sources, None)
                    .expect("restore including failed input code");
                assert_eq!(session.host_calls(), calls);
                assert_eq!(text(&io.err), "", "restore printed the old panic");
            }
        });
    }
}

/// Historical replay can become the initialized base of new extensions.
/// In particular, a base containing several inputs is one code epoch,
/// rather than one initialized epoch per source input.
#[test]
fn a_historical_rebuild_adopts_a_linked_base_on_both_hosts() {
    use std::io::Write as _;
    with_session(|session, io| {
        session.set_journal_cap(1);
        let store = hd_testkit::warm_std_store();
        let mut files = hd_project::MemorySources::default();
        let mut metadata = hd_driver::Session::linked();
        let sources = [
            (
                1,
                include_str!(
                    "programs/repl/a_historical_rebuild_adopts_a_linked_base_on_both_hosts_1.hd"
                ),
            ),
            (
                2,
                include_str!(
                    "programs/repl/a_historical_rebuild_adopts_a_linked_base_on_both_hosts_2.hd"
                ),
            ),
            (
                3,
                include_str!(
                    "programs/repl/a_historical_rebuild_adopts_a_linked_base_on_both_hosts_3.hd"
                ),
            ),
            (
                4,
                include_str!(
                    "programs/repl/a_historical_rebuild_adopts_a_linked_base_on_both_hosts_4.hd"
                ),
            ),
        ];
        let mut modules = Vec::new();
        for (offset, &(number, source)) in sources[..3].iter().enumerate() {
            files.insert(&hd_project::repl_file(number), source);
            let mut out = build_linked_input(&files, &store, &metadata, &[], number);
            assert!(!out.diags.has_errors(), "{}", out.render());
            let wasm = out.wasm.take().unwrap();
            let ran = session
                .run(&wasm, &sources[..=offset], Some(number))
                .unwrap();
            assert_eq!(ran.live, Some((Outcome::Exit(0), End::Exit(0))));
            metadata.add(out.session_added.take().unwrap());
            modules.push(wasm);
        }
        let mut metadata = hd_driver::Session::linked();
        let mut base = build_linked_input(&files, &store, &metadata, &[], 3);
        assert!(!base.diags.has_errors(), "{}", base.render());
        let base_wasm = base.wasm.take().unwrap();
        let calls = session.host_calls();
        let rebuilt = session.run(&base_wasm, &sources[..3], None).unwrap();
        assert_eq!(rebuilt.kept, [1, 2, 3]);
        assert_eq!(session.host_calls(), calls, "rebuild repeated random calls");
        metadata.add(base.session_added.take().unwrap());
        let restored = session.run(&base_wasm, &sources[..3], None).unwrap();
        assert_eq!(restored.kept, [1, 2, 3]);
        assert_eq!(session.host_calls(), calls, "base restore repeated calls");
        files.insert(&hd_project::repl_file(4), sources[3].1);
        let out = build_linked_input(&files, &store, &metadata, &[], 4);
        assert!(!out.diags.has_errors(), "{}", out.render());
        let tail = out.wasm.unwrap();
        let next = session.run(&tail, &sources, Some(4)).unwrap();
        assert_eq!(next.kept, [1, 2, 3]);
        assert_eq!(next.live, Some((Outcome::Exit(0), End::Exit(0))));
        let restored = session.run(&tail, &sources, None).unwrap();
        assert_eq!(restored.kept, [1, 2, 3, 4]);
        assert_eq!(session.host_calls(), calls + 1);
        assert_eq!(text(&io.out), "");
        assert_eq!(text(&io.err), "");
        session.clear().unwrap();
        let restarted = session.run(&modules[0], &sources[..1], Some(1)).unwrap();
        assert!(restarted.kept.is_empty());
        assert_eq!(restarted.live, Some((Outcome::Exit(0), End::Exit(0))));

        let host = hd_base::path::canonicalize(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../host/core.ts"),
        )
        .unwrap();
        let pairs = sources
            .iter()
            .map(|(n, s)| format!("[{n},{s:?}]"))
            .collect::<Vec<_>>()
            .join(",");
        let script = format!(
            r"
import assert from 'node:assert/strict';
import {{pathToFileURL}} from 'node:url';
const {{createSession}} = await import(new URL('session.ts', pathToFileURL({host:?})));
const sources = [{pairs}];
const modules = {modules:?}.map(bytes => new Uint8Array(bytes));
const base = new Uint8Array({base_wasm:?});
const tail = new Uint8Array({tail:?});
const errors = [];
const sink = {{out: t => errors.push(t), err: t => errors.push(t)}};
const session = createSession(sink, {{}}, null, {{journalCap: 1}});
const fresh = createSession(sink, {{}}, null, {{journalCap: 1}});
try {{
    for (const [at, wasm] of modules.entries()) {{
        assert.equal((await session.run(wasm, sources.slice(0, at + 1), at + 1)).live.status, 0);
    }}
    const history = session.journal();
    const calls = session.hostCalls();
    const rebuilt = await session.run(base, sources.slice(0, 3), null);
    assert.deepEqual(rebuilt.kept, [1, 2, 3]);
    assert.equal(session.checkpointStats().epochs, 1);
    assert.equal(session.hostCalls(), calls);
    assert.deepEqual((await session.run(base, sources.slice(0, 3), null)).kept, [1, 2, 3]);
    assert.equal(session.hostCalls(), calls);
    assert.equal((await session.run(tail, sources, 4)).live.status, 0);
    assert.deepEqual((await session.run(tail, sources, null)).kept, [1, 2, 3, 4]);
    assert.equal(session.hostCalls(), calls + 1);
    // A browser worker rebuild uses history, not a copied provider snapshot.
    assert.deepEqual((await fresh.run(base, sources.slice(0, 3), null, history)).kept, [1, 2, 3]);
    assert.equal(fresh.hostCalls(), 0);
    assert.equal((await fresh.run(tail, sources, 4)).live.status, 0);
    assert.deepEqual((await fresh.run(tail, sources, null)).kept, [1, 2, 3, 4]);
    assert.equal(fresh.hostCalls(), 1);
    session.clear();
    fresh.clear();
    for (const cleared of [session, fresh]) {{
        const restarted = await cleared.run(modules[0], sources.slice(0, 1), 1);
        assert.deepEqual(restarted.kept, []);
        assert.equal(restarted.live.status, 0);
    }}
    assert.deepEqual(errors, []);
}} finally {{ session.close(); fresh.close(); }}
",
            host = host.to_string_lossy()
        );
        let mut child = hd_testkit::node::command()
            .args(["--input-type=module"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("Node");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(script.as_bytes())
            .unwrap();
        let result = child.wait_with_output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    });
}

/// A type introduced after the base needs new release-table slots. Its
/// cyclic graph and a closure retaining it survive every code epoch.
#[test]
fn linked_cycles_and_captured_references_survive_checkpoint_restore() {
    use std::io::Write as _;
    for cap in [1, 20_000] {
        with_session(move |session, io| {
            session.set_journal_cap(cap);
            let store = hd_testkit::warm_std_store();
            let mut files = hd_project::MemorySources::default();
            let mut metadata = hd_driver::Session::linked();
            let sources = [
                (
                    1,
                    include_str!(
                        "programs/repl/linked_cycles_and_captured_references_survive_checkpoint_restore_input_1.hd"
                    ),
                ),
                (
                    2,
                    include_str!(
                        "programs/repl/linked_cycles_and_captured_references_survive_checkpoint_restore_1.hd"
                    ),
                ),
                (
                    3,
                    include_str!(
                        "programs/repl/linked_cycles_and_captured_references_survive_checkpoint_restore_2.hd"
                    ),
                ),
                (
                    4,
                    include_str!(
                        "programs/repl/linked_cycles_and_captured_references_survive_checkpoint_restore_3.hd"
                    ),
                ),
                (
                    5,
                    include_str!(
                        "programs/repl/linked_cycles_and_captured_references_survive_checkpoint_restore_4.hd"
                    ),
                ),
            ];
            let mut modules = Vec::new();
            for (at, &(number, source)) in sources.iter().enumerate() {
                files.insert(&hd_project::repl_file(number), source);
                let mut out = build_linked_input(&files, &store, &metadata, &[], number);
                assert!(!out.diags.has_errors(), "{}", out.render());
                let wasm = out.wasm.take().unwrap();
                let ran = session.run(&wasm, &sources[..=at], Some(number)).unwrap();
                assert_eq!(
                    ran.live,
                    Some((Outcome::Exit(0), End::Exit(0))),
                    "{}",
                    text(&io.err)
                );
                metadata.add(out.session_added.take().unwrap());
                let journal = session.journal().unwrap().to_vec();
                session.run(&wasm, &sources[..=at], None).unwrap();
                assert_eq!(session.journal(), Some(journal.as_slice()));
                modules.push(wasm);
            }
            assert_eq!(session.host_calls(), 0);
            assert_eq!(text(&io.out), "");
            assert_eq!(text(&io.err), "");
            let host = hd_base::path::canonicalize(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../host/core.ts"),
            )
            .unwrap();
            let pairs = sources
                .iter()
                .map(|(n, s)| format!("[{n},{s:?}]"))
                .collect::<Vec<_>>()
                .join(",");
            let script = format!(
                r"
import assert from 'node:assert/strict';
import {{pathToFileURL}} from 'node:url';
const {{createSession}} = await import(new URL('session.ts', pathToFileURL({host:?})));
const sources = [{pairs}];
const modules = {modules:?}.map(bytes => new Uint8Array(bytes));
const errors = [];
const session = createSession({{out: t => errors.push(t), err: t => errors.push(t)}}, {{}}, null, {{journalCap: {cap}}});
try {{
    for (const [at, wasm] of modules.entries()) {{
        const texts = sources.slice(0, at + 1);
        assert.equal((await session.run(wasm, texts, at + 1)).live.status, 0);
        const journal = session.journal();
        assert.deepEqual((await session.run(wasm, texts, null)).kept, texts.map(([n]) => n));
        assert.deepEqual(session.journal(), journal);
        assert.equal(session.hostCalls(), 0);
    }}
    assert.deepEqual(errors, []);
}} finally {{ session.close(); }}
",
                host = host.to_string_lossy()
            );
            let mut child = hd_testkit::node::command()
                .args(["--input-type=module"])
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .expect("Node");
            child
                .stdin
                .take()
                .unwrap()
                .write_all(script.as_bytes())
                .unwrap();
            let result = child.wait_with_output().unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
        });
    }
}
