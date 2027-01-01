//! The native session: inputs the driver builds with `Goal::ReplInput`
//! run one after another. Each input's build is one linear module of the
//! session's inputs (`pkg.emit.entry.Entry.Inputs`), and the session
//! replays the earlier inputs from its journal before it runs the new one.
//!
//! These look at what a session records. What its inputs show and keep, also
//! through a checkpoint, is `crates/hd_command/tests/command/tests/session.hd`
//! and the session cases of `spec/conformance/cli`.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use hd_base::wire::Reader;
use hd_run::durable::{NoHost, op};
use hd_run::journal::{End, read_handles, tag};
use hd_run::{HostSetup, Outcome};

use hd_host::internals::Shared;
use hd_host::{EngineConfig, HostIo, NativeEngine, NativeSession, Ran, thread_stack};
use hd_stages::{Program, StageRunner as _};
use hd_stages_native::Stages;

#[path = "session_parity_tests.rs"]
mod parity;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Value {
    Void,
    Int(i64),
    F64(u64),
    Pair(i32, i32),
}

fn read_reply(r: &mut Reader<'_>) -> (Value, Option<Vec<u8>>) {
    let value = match r.u8() {
        tag::VAL_VOID => Value::Void,
        tag::VAL_INT => Value::Int(r.u64().cast_signed()),
        tag::VAL_F64 => Value::F64(r.u64()),
        tag::VAL_PAIR => Value::Pair(r.u32().cast_signed(), r.u32().cast_signed()),
        other => panic!("unknown value tag {other}"),
    };
    let result = (r.u8() == 1).then(|| r.blob().to_vec());
    (value, result)
}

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
        Stages::kept(dir.as_ref(), &[Program::Durable], |why| panic!("{why}"))
    });
    stages.tool(Program::Durable).expect("durable stage")
}

/// Decodes a REPL journal through `durable` stage job `op::SESSION_DECODE`.
pub(crate) fn decode_journal(bytes: &[u8]) -> (usize, Vec<(u32, Event)>) {
    let stage = hd_stages::durable::session(durable_stage());
    let mut job = Vec::with_capacity(1 + bytes.len());
    job.push(op::SESSION_DECODE);
    job.extend_from_slice(bytes);
    let reply = stage
        .lock()
        .unwrap()
        .ask(job, &mut NoHost)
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
            _ => Event::End(End::read(&mut r).expect("end")),
        };
        events.push((framed_len, event));
    }
    assert!(r.ok() && r.at_end(), "session decode reply did not read");
    (valid, events)
}

/// A session's standard output and error, read after each input.
pub(crate) struct Streams {
    pub(crate) out: Shared,
    pub(crate) err: Shared,
}

/// Runs `body` with a new session, on a thread with the stack it needs.
pub(crate) fn with_session(body: impl FnOnce(&mut NativeSession, &Streams) + Send) {
    let config = EngineConfig {
        linked: true,
        ..EngineConfig::default()
    };
    let result = std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(thread_stack(&config))
            .spawn_scoped(scope, move || {
                let engine = NativeEngine::new(config).expect("engine");
                let streams = Streams {
                    out: Shared::default(),
                    err: Shared::default(),
                };
                let io = HostIo {
                    out: Box::new(streams.out.clone()),
                    err: Box::new(streams.err.clone()),
                    input: None,
                    process: false,
                };
                let setup = HostSetup {
                    grants: hd_run::Grants::default(),
                    limits: hd_run::Limits::default(),
                    args: Vec::new(),
                    program: String::new(),
                };
                let journal = hd_stages::durable::session(durable_stage());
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
    pub(crate) session: &'s mut NativeSession,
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
    /// The engine that runs the modules, where not only the native one does.
    target: hd_base::EngineTarget,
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
            self.target,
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

pub(crate) fn repl(session: &mut NativeSession) -> Repl<'_> {
    Repl {
        session,
        std: hd_testkit::std_library(),
        files: hd_project::MemorySources::default(),
        next: 0,
        kept: BTreeMap::new(),
        store: hd_testkit::warm_std_store(),
        metadata: hd_driver::Session::linked(),
        target: hd_base::EngineTarget::Native,
    }
}

pub(crate) fn text(stream: &Shared) -> String {
    String::from_utf8(stream.take()).expect("UTF-8")
}

/// The journal's rows, decoded, as kind and method: what a test compares.
fn journal_shape(session: &NativeSession) -> Vec<String> {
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
    use hd_host::internals::{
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
    target: hd_base::EngineTarget,
) -> hd_driver::Output {
    build_linked_host(
        &hd_testkit::serial_host(files, store),
        metadata,
        failed,
        (1, number),
        target,
    )
}

/// Builds the inputs `from` to `number` on `host`, whose std the build uses.
/// `hd repl` builds the next input alone, `from` itself: `metadata` says which
/// earlier ones it reaches, so a build does not grow with the session.
/// Only a module for V8 (`target`) runs on both engines.
fn build_linked_host(
    host: &hd_driver::Host<'_>,
    metadata: &hd_driver::Session,
    failed: &[u32],
    (from, number): (u32, u32),
    target: hd_base::EngineTarget,
) -> hd_driver::Output {
    hd_driver::build_packages(
        host,
        "app",
        &hd_driver::Packages {
            build_profile: hd_driver::BuildProfile::Checked,
            target,
            session: Some(metadata),
            failed_inputs: failed,
            inputs_from: Some(from),
            ..hd_driver::Packages::default()
        },
        &hd_driver::Goal::ReplInput { input: number },
    )
}
