//! The wasmtime session: inputs the driver builds with `Goal::ReplInput`
//! run one after another. Each input's build is one linear module of the
//! session's inputs (`pkg.emit.entry.Entry.Inputs`), and the session
//! replays the earlier inputs from its journal before it runs the new one.
//!
//! These look at what a session records and at its checkpoints. What its
//! inputs show and keep is `crates/hd_command/tests/command/tests/session.hd`
//! and the session cases of `spec/conformance/cli`.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use hd_base::wire::Reader;
use hd_run::journal::{End, Value, read_end, read_handles, read_reply};
use hd_run::{HostSetup, Outcome};

use hd_run_wasmtime::internals::{SessionExt, Shared};
use hd_run_wasmtime::{EngineConfig, HostIo, Ran, WasmtimeEngine, WasmtimeSession, thread_stack};
use hd_stages::{Program, StageRunner as _};
use hd_stages_wasmtime::Stages;

#[path = "session_parity_tests.rs"]
mod parity;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Request {
    Args(Vec<u8>),
    Digest { len: u64, digest: u64 },
}

impl Request {
    fn of(args: &[u8]) -> Request {
        if args.len() <= 8 {
            Request::Args(args.to_vec())
        } else {
            Request::Digest {
                len: args.len() as u64,
                digest: hd_run::journal::request_digest(args),
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Event {
    Header {
        format: u64,
        execution: u128,
    },
    Input {
        number: u32,
        source: u128,
        module: u128,
    },
    Call {
        module: String,
        name: String,
        request: Request,
        value: Value,
        result: Option<Vec<u8>>,
    },
    Finish {
        handle: u32,
        value: Value,
        result: Option<Vec<u8>>,
    },
    Wake {
        poll: u64,
        handles: Vec<u32>,
    },
    Block {
        handles: Vec<u32>,
    },
    Abort {
        handle: u32,
    },
    Cancel {
        poll: u64,
    },
    End(End),
}

pub(crate) fn durable_stage() -> Box<dyn hd_stages::Front> {
    static STAGES: OnceLock<Stages> = OnceLock::new();
    let stages = STAGES.get_or_init(|| {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/stages/native");
        let stages = hd_stages::StageDir::dev().expect("checkout stages");
        let program = Program::Durable;
        let hash = stages.hash(program).expect("durable hash");
        let image = move || {
            let wasm = stages.read(program)?;
            hd_run_wasmtime::kept_stage(dir.as_ref(), program.name(), &wasm)
        };
        Stages::new(vec![(program, hash, Box::new(image))], |why| {
            panic!("{why}")
        })
    });
    stages.tool(Program::Durable).expect("durable stage")
}

/// Decodes a REPL journal through `durable` stage job 30, using `hd_run::journal`'s
/// own wire readers.
pub(crate) fn decode_journal(bytes: &[u8]) -> (usize, Vec<(u32, Event)>) {
    const SESSION_DECODE: u8 = 30;
    let stage = hd_stages::durable::session::backend(durable_stage());
    let mut job = Vec::with_capacity(1 + bytes.len());
    job.push(SESSION_DECODE);
    job.extend_from_slice(bytes);
    let reply = stage
        .lock()
        .unwrap()
        .ask(job)
        .expect("session decode job runs");
    let mut r = Reader::new(&reply);
    assert_eq!(r.u8(), 1, "decode failed: {}", r.str());
    let valid = usize::try_from(r.u64()).expect("valid length");
    let count = r.count();
    let mut events = Vec::with_capacity(count);
    for _ in 0..count {
        let framed_len = r.u32();
        let event = match r.u8() {
            0 => Event::Header {
                format: r.u64(),
                execution: r.hash().0,
            },
            1 => Event::Input {
                number: r.u32(),
                source: r.hash().0,
                module: r.hash().0,
            },
            2 => {
                let module = r.str().to_owned();
                let name = r.str().to_owned();
                let request = if r.u8() == 0 {
                    Request::Args(r.blob().to_vec())
                } else {
                    Request::Digest {
                        len: r.u64(),
                        digest: r.u64(),
                    }
                };
                let (value, result) = read_reply(&mut r);
                Event::Call {
                    module,
                    name,
                    request,
                    value,
                    result,
                }
            }
            3 => {
                let handle = r.u32();
                let (value, result) = read_reply(&mut r);
                Event::Finish {
                    handle,
                    value,
                    result,
                }
            }
            4 => Event::Wake {
                poll: r.u64(),
                handles: read_handles(&mut r),
            },
            5 => Event::Block {
                handles: read_handles(&mut r),
            },
            6 => Event::Abort { handle: r.u32() },
            7 => Event::Cancel { poll: r.u64() },
            _ => Event::End(read_end(&mut r)),
        };
        events.push((framed_len, event));
    }
    assert!(r.ok() && r.at_end(), "session decode reply did not read");
    (valid, events)
}

#[test]
fn past_the_cap_recording_stops_with_one_notice_through_durable_stage() {
    use hd_run::journal::Recorder;
    let stage = hd_stages::durable::session::backend(durable_stage());
    let mut r = Recorder::new(stage, 80, 0);
    assert!(!r.take_notice());
    for _ in 0..3 {
        r.call(0, "hd:Clock", "now", &[], Value::Int(1), None);
    }
    assert!(r.journal().is_some());
    for _ in 0..10 {
        r.call(0, "hd:Clock", "now", &[], Value::Int(1), None);
    }
    assert_eq!(r.journal(), None);
    assert!(r.take_notice());
    assert!(!r.take_notice());
    assert_eq!(r.end(End::Exit(0)), Ok(()));
    assert_eq!(r.journal(), None);
    assert!(!r.take_notice());
}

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
                let journal = hd_stages::durable::session::backend(durable_stage());
                let mut session = engine.session(&setup, io, journal).expect("session");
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
    store: hd_testkit::OverlayStore<'static>,
    /// What the session's linked modules hold, for the next build.
    metadata: hd_driver::Session,
}

impl Repl<'_> {
    /// Builds the next input over the kept ones and runs it.
    pub(crate) fn input(&mut self, text: &str) -> Outcome {
        let built = self.build(text);
        self.run(built)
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
    let bytes = session.journal().expect("recording");
    let (valid, rows) = decode_journal(bytes);
    assert_eq!(valid, bytes.len());
    rows.iter()
        .map(|(_, event)| match event {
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
            // `List.index` panics with a category and a message, which a dev build
            // writes with what stands between and after them.
            "call hd:rt stderr",
            "call hd:rt stderr",
            "call hd:rt stderr",
            "call hd:rt stderr",
            "end Trapped",
        ]);
        assert_eq!(journal_shape(repl.session), want);
        let (_, rows) = decode_journal(repl.session.journal().expect("recording"));
        let events: Vec<_> = rows.into_iter().map(|(_, event)| event).collect();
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
        // The panic stub follows the line write; its report uses four stderr calls.
        let panic_at = 14 + write.len();
        assert!(matches!(
            &events[panic_at],
            Event::Call { request: Request::Args(args), .. } if args.is_empty()
        ));
        for (offset, chunk) in [
            b"index-out-of-bounds".as_slice(),
            b": ".as_slice(),
            b"list index out of bounds".as_slice(),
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
        let (_, rows) = decode_journal(repl.session.journal().expect("recording"));
        let calls: Vec<usize> = rows
            .iter()
            .filter(|(_, event)| matches!(event, Event::Call { .. }))
            .map(|(len, _)| *len as usize)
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
            let (_, decoded) = decode_journal(session.journal().unwrap());
            let input_count = decoded
                .iter()
                .filter(|(_, event)| matches!(event, Event::Input { .. }))
                .count();
            assert_eq!(input_count, 12);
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
