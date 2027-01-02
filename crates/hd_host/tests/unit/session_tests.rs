//! The native session: inputs the driver builds each as one module
//! run one after another. Each input's build is one linear module of the
//! session's inputs (`pkg.emit.entry.Entry.Inputs`), and the session
//! replays the earlier inputs over its record before it runs the new one.
//!
//! These look at what a session records. What its inputs show and keep, also
//! through a checkpoint, is `crates/hd_command/tests/command/tests/session.hd`
//! and the session cases of `spec/conformance/cli`.

use std::collections::BTreeMap;

use hd_run::durable::End;
use hd_run::{HostSetup, Outcome};

use hd_host::internals::{SessionExt, Shared};
use hd_host::{EngineConfig, HostIo, NativeEngine, NativeSession, Ran, thread_stack};
use hd_testkit::builds::{Goal, Wanted, build};

#[path = "session_parity_tests.rs"]
mod parity;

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
                let journal = crate::durable_stage::of_session();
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
    /// Modules of std that every build of the session has in place of std's own.
    std: &'s [(&'s str, &'s str)],
    /// The path and the text of each input, by its number.
    files: BTreeMap<u32, (String, String)>,
    next: u32,
    /// The text of each input the session keeps, and whether it ended
    /// with status 0, so later inputs see it.
    kept: BTreeMap<u32, (String, bool)>,
    /// What the session's linked modules hold, for the next build.
    deltas: Vec<Vec<u8>>,
    /// The build of the modules, which says what engine runs them. Only one for V8
    /// runs on both.
    engine: &'static str,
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
        let file = format!("repl#{n}");
        self.files.insert(n, (file, text.to_owned()));
        let out = self.build_from((n, n), &self.deltas);
        Built {
            number: n,
            source: text.to_owned(),
            wasm: out.wasm,
            delta: out.delta,
        }
    }

    /// The module of the kept inputs `from` to `number`, of a session whose earlier
    /// modules left `deltas`, which say what it reads from them. `hd repl` builds the
    /// next input alone, `from` itself.
    fn build_from(&self, (from, number): (u32, u32), deltas: &[Vec<u8>]) -> Linked {
        let of = Wanted {
            files: &(self.files.iter())
                .filter(|(n, _)| **n <= number)
                .map(|(_, (path, text))| (&path[..], &text[..]))
                .collect::<Vec<_>>(),
            build: self.engine,
            goal: Goal::Input {
                from,
                number,
                failed: self.failed(),
            },
            std: self.std,
            ..Wanted::default()
        };
        let deltas: Vec<&[u8]> = deltas.iter().map(Vec::as_slice).collect();
        let out = build(&deltas, &of);
        assert!(out.reports.is_empty(), "{number}: {:?}", out.reports);
        Linked {
            wasm: out.wasm.expect("a module"),
            delta: out.delta.expect("linked metadata"),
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
            self.files.remove(&built.number);
        } else {
            self.deltas.push(built.delta);
            self.kept
                .insert(built.number, (built.source, end == End::Exit(0)));
        }
        outcome
    }

    /// Forgets the inputs a run skipped or dropped.
    fn forget(&mut self, ran: &Ran) {
        for n in ran.skipped.iter().chain(&ran.dropped) {
            self.kept.remove(n);
            self.files.remove(n);
        }
    }
}

/// An input built for a session: its number, text and the session program.
struct Built {
    number: u32,
    source: String,
    wasm: Vec<u8>,
    delta: Vec<u8>,
}

/// A module of a session's inputs, and what it leaves for the next one.
struct Linked {
    wasm: Vec<u8>,
    delta: Vec<u8>,
}

pub(crate) fn repl(session: &mut NativeSession) -> Repl<'_> {
    Repl {
        session,
        std: &[],
        files: BTreeMap::new(),
        next: 0,
        kept: BTreeMap::new(),
        deltas: Vec::new(),
        engine: "native",
    }
}

pub(crate) fn text(stream: &Shared) -> String {
    String::from_utf8(stream.take()).expect("UTF-8")
}

/// A session records each host call of each input, in the order they happened:
/// its clock reading, the handle a sleep waits on, woken and then finished, its
/// text and newline write, then its panic report. A rebuild serves them again: it
/// makes no call, so a clock reads what it read, prints nothing, and leaves the
/// record as it was.
#[test]
fn a_session_records_each_input_s_host_calls_and_a_rebuild_serves_them() {
    let inputs = [
        "use std.time.{now, sleep, Duration}\n",
        "started := now().unix_milliseconds()\n",
        "sleep!(Duration.milliseconds(+1))\n",
        "println(\"hi\")\n",
        "x := [+1][3]\n",
    ];
    let shown = "println(\"$started\")\n";
    with_session(|session, io| {
        let mut repl = repl(session);
        for input in &inputs[..4] {
            assert_eq!(repl.input(input), Outcome::Exit(0), "{}", text(&io.err));
        }
        assert!(matches!(repl.input(inputs[4]), Outcome::Panic { .. }));
        assert_eq!(text(&io.out), "hi\n");
        assert_eq!(
            text(&io.err),
            "panic: index-out-of-bounds: list index out of bounds\n"
        );
        let told = repl.session.told().expect("the record");
        assert_eq!(
            told,
            [
                "input 1",
                "it ended",
                "input 2",
                "a call of hd:Clock now",
                "it ended",
                "input 3",
                "a call of hd:Clock sleep.start",
                "a wake after 1 polls",
                "the finish of operation 1",
                "it ended",
                "input 4",
                // A console write is one call that never suspends, of the text
                // and its newline.
                "a call of hd:Console write_sync",
                "it ended",
                "input 5",
                // `List.index` panics with a category and a message, which a dev
                // build writes with what stands between and after them.
                "a call of hd:rt panic",
                "a call of hd:rt stderr",
                "a call of hd:rt stderr",
                "a call of hd:rt stderr",
                "a call of hd:rt stderr",
                "it panicked",
            ]
        );
        let base = repl.build_from((1, 5), &[]);
        let sources: Vec<(u32, &str)> = (1..).zip(inputs).collect();
        let rebuilt = (repl.session.run(&base.wasm, &sources, None)).expect("it rebuilds");
        assert_eq!(rebuilt.kept, [1, 2, 3, 4, 5], "{:?}", rebuilt.reason);
        assert_eq!(
            (text(&io.out), text(&io.err)),
            <(String, String)>::default()
        );
        assert_eq!(repl.session.told().expect("the record"), told);

        repl.deltas = vec![base.delta];
        assert_eq!(repl.input(shown), Outcome::Exit(0), "{}", text(&io.err));
        let first = text(&io.out);
        let sources: Vec<(u32, &str)> = (1..).zip(inputs).chain([(6, shown)]).collect();
        let base = repl.build_from((1, 6), &[]);
        let rebuilt = (repl.session.run(&base.wasm, &sources, None)).expect("it rebuilds");
        assert_eq!(rebuilt.kept, [1, 2, 3, 4, 5, 6], "{:?}", rebuilt.reason);
        repl.deltas = vec![base.delta];
        assert_eq!(repl.input(shown), Outcome::Exit(0), "{}", text(&io.err));
        assert_eq!(text(&io.out), first);

        // An input whose text changed is dropped with every later one.
        let changed: Vec<(u32, &str)> = (1..)
            .zip(inputs)
            .map(|(n, text)| (n, if n == 3 { "+1\n" } else { text }))
            .collect();
        let rebuilt = (repl.session.run(&base.wasm, &changed, None)).expect("it rebuilds");
        assert_eq!(
            (rebuilt.kept, rebuilt.dropped),
            (vec![1, 2], vec![3, 4, 5, 6, 7])
        );
        assert_eq!(repl.session.told().expect("the record"), told[..5]);
    });
}

/// The runtime's inits run in the session's base alone, so a constant of
/// theirs that a later input is the first to read is stored by that input.
/// std has such a constant only while no base code reads it, so this std
/// gets one, `std.rt.memory`'s `PROBE`, and a module that reads it.
#[test]
fn a_later_input_first_reads_a_runtime_constant() {
    let memory = concat!(
        include_str!("../../../../lib/std/rt/memory.hd"),
        include_str!("programs/repl/a_later_input_first_reads_a_runtime_constant_memory.hd"),
    );
    let root = include_str!("../../../../lib/std/mod.hd")
        .replace("    validate,\n", "    validate,\n    session_probe,\n");
    let probe = include_str!("programs/repl/a_later_input_first_reads_a_runtime_constant_std.hd");
    let std = [
        ("rt/memory.hd", memory),
        ("mod.hd", &root),
        ("session_probe.hd", probe),
    ];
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
