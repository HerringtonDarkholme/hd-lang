//! The wasmtime session: inputs the driver builds with `Goal::ReplInput`
//! run one after another. Each input's build is one linear module of the
//! session's inputs (`pkg.emit.entry.Entry.Inputs`), and the session
//! replays the earlier inputs from its journal before it runs the new one.
//! A later input sees an earlier input's declarations and top-level
//! bindings by name. An input that is one expression shows its value, and
//! an input's top level may make bang calls.

use std::collections::BTreeMap;

use hd_run::journal::End;
use hd_run::{HostSetup, Outcome};

use crate::hd_source::{hd_path, hd_string};
use hd_run_wasmtime::internals::{SessionExt, Shared, WasmtimeInstanceExt};
use hd_run_wasmtime::{EngineConfig, HostIo, Ran, WasmtimeEngine, WasmtimeSession, thread_stack};

#[path = "session_parity_tests.rs"]
mod parity;

/// A session's standard output and error, read after each input.
struct Streams {
    out: Shared,
    err: Shared,
}

/// Runs `body` with a new session, on a thread with the stack it needs.
fn with_session(body: impl FnOnce(&mut WasmtimeSession, &Streams) + Send) {
    with_session_input(None, body);
}

/// `with_session`, with `input` as the session's standard input.
fn with_session_input(
    input: Option<&'static [u8]>,
    body: impl FnOnce(&mut WasmtimeSession, &Streams) + Send,
) {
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
                    input: input.map(|b| Box::new(b) as Box<dyn std::io::BufRead + Send>),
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
struct Repl<'s> {
    session: &'s mut WasmtimeSession,
    /// The std every build of the session uses.
    std: &'s hd_driver::StandardLibrary,
    files: hd_project::MemorySources,
    next: u32,
    /// The text of each input the session keeps, and whether it ended
    /// with status 0, so later inputs see it.
    kept: BTreeMap<u32, (String, bool)>,
    /// The build cache every build of the session shares.
    store: hd_cache::MemoryStore,
    /// What the session's linked modules hold, for the next build.
    metadata: hd_driver::Session,
}

impl Repl<'_> {
    /// Builds the next input over the kept ones and runs it.
    fn input(&mut self, text: &str) -> Outcome {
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

fn repl(session: &mut WasmtimeSession) -> Repl<'_> {
    Repl {
        session,
        std: hd_testkit::std_library(),
        files: hd_project::MemorySources::default(),
        next: 0,
        kept: BTreeMap::new(),
        store: hd_cache::MemoryStore::default(),
        metadata: hd_driver::Session::linked(),
    }
}

fn text(stream: &Shared) -> String {
    String::from_utf8(stream.take()).expect("UTF-8")
}

/// `cli.repl.panic.mutations`, the spec's `log` example: input 1 binds
/// the mutable list `log`; input 2 pushes to it and then panics; input 3
/// sees the push.
#[test]
fn a_panicking_input_keeps_its_changes_to_earlier_values() {
    let in1 = "let mut log: List[string] = []\n";
    let in2 =
        include_str!("programs/repl/a_panicking_input_keeps_its_changes_to_earlier_values.hd");
    let in3 = "println(\"${log.len()}: ${log.join(\", \")}\")\n";
    with_session(|session, io| {
        let mut repl = repl(session);
        assert_eq!(repl.input(in1), Outcome::Exit(0), "{}", text(&io.err));
        assert!(matches!(repl.input(in2), Outcome::Panic { .. }));
        assert_eq!(
            text(&io.err),
            "panic: index-out-of-bounds: list index out of bounds\n"
        );
        assert_eq!(repl.input(in3), Outcome::Exit(0), "{}", text(&io.err));
        assert_eq!(text(&io.out), "1: started\n");
    });
}

/// `cli.repl.panic`: a panic inside deferred cleanup leaves the forbidden-context
/// counter set; the session resets it, so the next input's `println`
/// works.
#[test]
fn an_input_after_a_panic_inside_defer_prints() {
    let in1 = "println(\"ready\")\n";
    let in2 = include_str!("programs/repl/an_input_after_a_panic_inside_defer_prints.hd");
    let in3 = "println(\"after\")\n";
    with_session(|session, io| {
        let mut repl = repl(session);
        assert_eq!(repl.input(in1), Outcome::Exit(0), "{}", text(&io.err));
        assert_eq!(text(&io.out), "ready\n");
        assert!(matches!(repl.input(in2), Outcome::Panic { .. }));
        assert_eq!(
            text(&io.err),
            "panic: index-out-of-bounds: list index out of bounds\n"
        );
        assert_eq!(repl.input(in3), Outcome::Exit(0), "{}", text(&io.err));
        assert_eq!(text(&io.out), "after\n");
        assert_eq!(text(&io.err), "");
    });
}

/// `cli.repl.host.once`: an input's host calls happen when it runs, and
/// later inputs, which call a function of an earlier one, repeat none.
#[test]
fn an_input_writes_its_output_once() {
    let in1 = include_str!("programs/repl/an_input_writes_its_output_once.hd");
    let in2 = "println(\"one\")\n";
    let in3 = "println(twice(+21))\n";
    let in4 = "println(twice(+1))\n";
    with_session(|session, io| {
        let mut repl = repl(session);
        assert_eq!(repl.input(in1), Outcome::Exit(0), "{}", text(&io.err));
        assert_eq!(text(&io.out), "");
        assert_eq!(repl.input(in2), Outcome::Exit(0), "{}", text(&io.err));
        assert_eq!(text(&io.out), "one\n");
        assert_eq!(repl.input(in3), Outcome::Exit(0), "{}", text(&io.err));
        assert_eq!(text(&io.out), "42\n");
        assert_eq!(repl.input(in4), Outcome::Exit(0), "{}", text(&io.err));
        assert_eq!(text(&io.out), "2\n");
        assert_eq!(text(&io.err), "");
    });
}

/// `cli.repl.declarations.bindings`, the spec's Redefinition example
/// without its redeclaration: input 2's function reads input 1's `rate`,
/// and `count`, bound with `let`, is assigned by the input after it and
/// read by the one after that.
#[test]
fn later_inputs_read_and_assign_earlier_bindings() {
    let inputs = [
        "rate := +3\n",
        include_str!("programs/repl/later_inputs_read_and_assign_earlier_bindings_1.hd"),
        "println(price(+2))\n",
        include_str!("programs/repl/later_inputs_read_and_assign_earlier_bindings_2.hd"),
        "println(doubled())\n",
        "let count = +1\n",
        "count = count + price(+1)\n",
        "println(count)\n",
    ];
    with_session(|session, io| {
        let mut repl = repl(session);
        for input in inputs {
            assert_eq!(repl.input(input), Outcome::Exit(0), "{}", text(&io.err));
        }
        assert_eq!(text(&io.out), "6\n12\n4\n");
    });
}

/// std's float-text tables are constant values (`module.init.constant`)
/// that input 1 never reads. Input 2 reads them first and sets them up;
/// input 3 reads them again, through a function of its own, from what an
/// earlier input set up.
#[test]
fn std_tables_take_their_values_where_an_input_first_holds_them() {
    let inputs = [
        include_str!(
            "programs/repl/std_tables_take_their_values_where_an_input_first_holds_them_1.hd"
        ),
        include_str!(
            "programs/repl/std_tables_take_their_values_where_an_input_first_holds_them_2.hd"
        ),
        include_str!(
            "programs/repl/std_tables_take_their_values_where_an_input_first_holds_them_3.hd"
        ),
    ];
    with_session(|session, io| {
        let mut repl = repl(session);
        for input in inputs {
            assert_eq!(repl.input(input), Outcome::Exit(0), "{}", text(&io.err));
        }
        assert_eq!(text(&io.out), "3\n1.5\n0.25\n");
    });
}

/// The `prices` example of `docs/compiler/live-execution.md` §2.2, with std's `Map`
/// stored by index: a function of input 2 reads the map input 1 binds,
/// after input 3 stored into it.
#[test]
fn a_function_sees_a_later_change_to_an_earlier_binding() {
    let inputs = [
        include_str!(
            "programs/repl/a_function_sees_a_later_change_to_an_earlier_binding_input_1.hd"
        ),
        include_str!("programs/repl/a_function_sees_a_later_change_to_an_earlier_binding.hd"),
        include_str!(
            "programs/repl/a_function_sees_a_later_change_to_an_earlier_binding_input_2.hd"
        ),
        include_str!(
            "programs/repl/a_function_sees_a_later_change_to_an_earlier_binding_input_3.hd"
        ),
    ];
    with_session(|session, io| {
        let mut repl = repl(session);
        for input in inputs {
            assert_eq!(repl.input(input), Outcome::Exit(0), "{}", text(&io.err));
        }
        assert_eq!(text(&io.out), "3\n");
    });
}

/// `cli.repl.value`: an input that is one expression shows its value as
/// `dbg` prints it, then ` : ` and its type, on standard output
/// (`cli.repl.value.stream`).
#[test]
fn an_expression_input_shows_its_value_and_type() {
    with_session(|session, io| {
        let mut repl = repl(session);
        assert_eq!(
            repl.input(include_str!(
                "programs/repl/an_expression_input_shows_its_value_and_type_input_1.hd"
            )),
            Outcome::Exit(0)
        );
        assert_eq!(text(&io.out), "[3, 6] : List[usize]\n");
        assert_eq!(text(&io.err), "");
    });
}

/// `cli.repl.value`: a value whose type implements neither `Display` nor
/// `Debug` shows too, field by field; a binding shows nothing, and a
/// later input shows it by name.
#[test]
fn a_value_without_debug_shows_too() {
    let inputs = [
        include_str!("programs/repl/a_value_without_debug_shows_too.hd"),
        "Point { x: +1, y: -2 }\n",
        "origin := Point { x: +0, y: +0 }\n",
        "origin\n",
    ];
    with_session(|session, io| {
        let mut repl = repl(session);
        for input in inputs {
            assert_eq!(repl.input(input), Outcome::Exit(0), "{}", text(&io.err));
        }
        assert_eq!(
            text(&io.out),
            "Point { x: 1, y: -2 } : Point\nPoint { x: 0, y: 0 } : Point\n"
        );
    });
}

/// An input of statements shows nothing of its own: its output is the
/// output its statements write. A `void` call shows no value either.
#[test]
fn a_statement_input_shows_nothing_extra() {
    let inputs = [
        "let total = +1\n",
        "total = total + +2\n",
        "println(total)\n",
        include_str!("programs/repl/a_statement_input_shows_nothing_extra.hd"),
    ];
    with_session(|session, io| {
        let mut repl = repl(session);
        for input in inputs {
            assert_eq!(repl.input(input), Outcome::Exit(0), "{}", text(&io.err));
        }
        assert_eq!(text(&io.out), "3\n1\n2\n");
        assert_eq!(text(&io.err), "");
    });
}

/// `cli.dbg.repl`: the `dbg` lines of an input print before its value
/// line.
#[test]
fn dbg_lines_print_before_the_value_line() {
    let in1 = include_str!("programs/repl/dbg_lines_print_before_the_value_line.hd");
    let in2 = "twice(+21) + twice(+1)\n";
    with_session(|session, io| {
        let mut repl = repl(session);
        assert_eq!(repl.input(in1), Outcome::Exit(0), "{}", text(&io.err));
        assert_eq!(repl.input(in2), Outcome::Exit(0), "{}", text(&io.err));
        assert_eq!(text(&io.err), "repl#1:2:5: x = 21\nrepl#1:2:5: x = 1\n");
        assert_eq!(text(&io.out), "44 : i32\n");
    });
}

/// An input's top level is a driver context, as `main!`'s body is: its
/// bang calls are polled to completion under the default profile.
#[test]
fn an_input_makes_bang_calls_at_top_level() {
    let manifest = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
    let inputs = [
        "use std.time.{sleep, Duration}\n".to_owned(),
        "sleep!(Duration.milliseconds(+1))\n".to_owned(),
        include_str!("programs/repl/an_input_makes_bang_calls_at_top_level.hd").to_owned(),
        format!(
            "text := read_text!(Path({})).unwrap_or(\"\")\n",
            hd_string(manifest)
        ),
        "println(text.contains(\"hd_run_wasmtime\"))\n".to_owned(),
        format!(
            "read_text!(Path({})).is_ok()\n",
            hd_string(&format!("{manifest}/missing"))
        ),
    ];
    with_session(|session, io| {
        let mut repl = repl(session);
        for input in &inputs {
            assert_eq!(repl.input(input), Outcome::Exit(0), "{}", text(&io.err));
        }
        assert_eq!(text(&io.out), "true\nfalse : bool\n");
        assert_eq!(text(&io.err), "");
    });
}

/// Inputs show values of many types, and the session still resets the
/// runtime state after a panic inside deferred cleanup (`cli.repl.panic`).
#[test]
fn inputs_show_values_and_go_on_after_a_panic_inside_defer() {
    let panics =
        include_str!("programs/repl/inputs_show_values_and_go_on_after_a_panic_inside_defer.hd");
    with_session(|session, io| {
        let mut repl = repl(session);
        assert_eq!(text(&io.out), "");
        assert_eq!(text(&io.err), "");
        for (input, shown) in [
            (
                include_str!(
                    "programs/repl/inputs_show_values_and_go_on_after_a_panic_inside_defer_input_1.hd"
                ),
                "3 : usize\n",
            ),
            (
                include_str!(
                    "programs/repl/inputs_show_values_and_go_on_after_a_panic_inside_defer_input_2.hd"
                ),
                "[3, 6] : List[usize]\n",
            ),
            (
                include_str!(
                    "programs/repl/inputs_show_values_and_go_on_after_a_panic_inside_defer_input_3.hd"
                ),
                "\"tea\" : string\n",
            ),
            (
                include_str!(
                    "programs/repl/inputs_show_values_and_go_on_after_a_panic_inside_defer_input_4.hd"
                ),
                "[1, -2] : List[i32]\n",
            ),
            (
                include_str!(
                    "programs/repl/inputs_show_values_and_go_on_after_a_panic_inside_defer_input_5.hd"
                ),
                "Option.Some(1.5) : f64?\n",
            ),
        ] {
            assert_eq!(repl.input(input), Outcome::Exit(0), "{}", text(&io.err));
            assert_eq!(text(&io.out), shown);
            assert_eq!(text(&io.err), "");
        }
        assert!(matches!(repl.input(panics), Outcome::Panic { .. }));
        assert_eq!(
            text(&io.err),
            "panic: index-out-of-bounds: list index out of bounds\n"
        );
        assert_eq!(
            repl.input(include_str!(
                "programs/repl/inputs_show_values_and_go_on_after_a_panic_inside_defer_input_6.hd"
            )),
            Outcome::Exit(0)
        );
        assert_eq!(text(&io.out), "after\n");
        assert_eq!(text(&io.err), "");
    });
}

/// `cli.repl.stop`: a loop input stopped from another thread ends as a
/// panicking input does; earlier values stay and the next input runs. It
/// computes, so it is stopped, not cancelled, though its module exports
/// `hd.cancel`.
#[test]
fn a_stopped_loop_input_ends_and_the_session_goes_on() {
    with_session(|session, io| {
        let stopper = session.stopper();
        let mut repl = repl(session);
        assert_eq!(repl.input("let kept = 7\n"), Outcome::Exit(0));
        // No input runs: harmless, and it does not stop the next input.
        stopper.stop();
        assert_eq!(repl.input("println(kept)\n"), Outcome::Exit(0));
        assert_eq!(text(&io.out), "7\n");
        assert_eq!(
            repl.input_stopped_after(
                include_str!("programs/repl/a_stopped_loop_input_ends_and_the_session_goes_on.hd"),
                &stopper,
                300
            ),
            Outcome::Stopped
        );
        assert_eq!(text(&io.err), "stopped\n");
        assert_eq!(repl.input("println(kept + 1)\n"), Outcome::Exit(0));
        assert_eq!(text(&io.out), "8\n");
        assert_eq!(text(&io.err), "");
    });
}

/// `cli.repl.cancel`: an input that waits on the host is cancelled at
/// once by `req.cancel.steps`, so its deferred callback runs; it ends as a
/// panicking input does: it adds no declaration, and the next input runs.
/// The next input's rebuild skips it (`cli.repl.rebuild.stopped`), so its
/// callback's change to an earlier binding is not restored.
#[test]
fn a_waiting_input_is_cancelled_and_its_defer_runs() {
    let nap = include_str!("programs/repl/a_waiting_input_is_cancelled_and_its_defer_runs_1.hd");
    with_session(|session, io| {
        let stopper = session.stopper();
        let mut repl = repl(session);
        for input in [
            "use std.time.{sleep, Duration}\n",
            "let mut log: List[string] = []\n",
        ] {
            assert_eq!(repl.input(input), Outcome::Exit(0), "{}", text(&io.err));
        }
        let started = std::time::Instant::now();
        assert_eq!(repl.input_stopped_waiting(nap, &stopper), Outcome::Stopped);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "the cancel waited for the timer: {:?}",
            started.elapsed()
        );
        assert_eq!(text(&io.err), "cancelled\n");
        // `nap` was not declared (`cli.repl.panic.declarations`).
        assert_eq!(
            repl.input(include_str!(
                "programs/repl/a_waiting_input_is_cancelled_and_its_defer_runs_2.hd"
            )),
            Outcome::Exit(0),
            "{}",
            text(&io.err)
        );
        assert_eq!(repl.input("println(nap())\n"), Outcome::Exit(0));
        assert_eq!(text(&io.out), "\n");
        assert_eq!(text(&io.err), "");
    });
}

/// A cancelled input's timer goes with it: it does not wake a later
/// input's own `sleep!`, which still lasts its whole duration.
#[test]
fn a_cancelled_input_leaves_no_timer_behind() {
    with_session(|session, io| {
        let stopper = session.stopper();
        let mut repl = repl(session);
        assert_eq!(
            repl.input("use std.time.{sleep, Duration}\n"),
            Outcome::Exit(0),
            "{}",
            text(&io.err)
        );
        // The second input starts before the first's timer is due, unless the
        // machine is slow to compile it: then the timer is longer.
        for timer in [1500, 8000, 30_000] {
            let cancelled = std::time::Instant::now();
            let first = format!("sleep!(Duration.milliseconds(+{timer}))\n");
            assert_eq!(
                repl.input_stopped_waiting(&first, &stopper),
                Outcome::Stopped
            );
            assert_eq!(text(&io.err), "cancelled\n");
            assert!(!repl.session.pending(), "the cancelled timer is pending");
            // The cancelled timer would be due during this input's wait.
            let started = std::time::Instant::now();
            let second = format!("sleep!(Duration.milliseconds(+{}))\n", timer + 500);
            assert_eq!(
                repl.input(&format!("{second}println(\"woke\")\n")),
                Outcome::Exit(0),
                "{}",
                text(&io.err)
            );
            let slept = started.elapsed();
            let wait = |ms| std::time::Duration::from_millis(ms);
            assert!(slept >= wait(timer + 500), "woken early: {slept:?}");
            assert_eq!(text(&io.out), "woke\n");
            assert_eq!(text(&io.err), "");
            if started.duration_since(cancelled) < wait(timer) {
                return;
            }
        }
        panic!("each second input started after the first's timer was due");
    });
}

/// An input that panics while its timer is pending leaves no host
/// operation behind, which could wake a later input or keep its wait from
/// being a deadlock.
#[test]
fn a_panicking_input_leaves_no_operation_pending() {
    let input = include_str!("programs/repl/a_panicking_input_leaves_no_operation_pending.hd");
    with_session(|session, io| {
        let mut repl = repl(session);
        assert!(matches!(repl.input(input), Outcome::Panic { .. }));
        assert_eq!(
            text(&io.err),
            "panic: index-out-of-bounds: list index out of bounds\n"
        );
        assert!(!repl.session.pending(), "the timer is still pending");
    });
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
            "call hd:rt stderr",
            "call hd:rt stderr",
            // std List.index calls panic_with, which writes category, separator, message, newline.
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
        // The panic stub follows the line write; its report uses four stderr calls.
        let panic_at = 14 + write.len();
        assert!(matches!(
            &events[panic_at],
            Event::Call { request: Request::Args(args), .. } if args.is_empty()
        ));
        // The std panic_with call separates its category and message. The
        // full report above remains identical to the former builtin's report.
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
    let store = hd_cache::MemoryStore::default();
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

/// `cli.repl.rebuild` and `cli.repl.host.once`: a session that read the
/// clock, a file and standard input is rebuilt with every host result
/// served from its journal. No host call is made again, nothing is
/// printed again, the file's new text is not read, and the bindings are
/// the same. The session then goes on live, recording after the replayed
/// inputs.
#[test]
fn a_rebuilt_session_repeats_no_host_call() {
    let path = std::env::temp_dir().join(format!("hd-rebuild-{}.txt", std::process::id()));
    std::fs::write(&path, "first text").expect("writes");
    let inputs = [
        include_str!("programs/repl/a_rebuilt_session_repeats_no_host_call.hd").to_owned(),
        "started := now().unix_milliseconds()\n".to_owned(),
        format!(
            "text := read_text!(Path({})).unwrap_or(\"\")\n",
            hd_path(&path)
        ),
        "answer := read_line!()\n".to_owned(),
        "println(\"read ${text}\")\n".to_owned(),
    ];
    let shown = ["started\n", "text\n", "answer\n"];
    with_session_input(Some(b"typed line\n"), |session, io| {
        let mut repl = repl(session);
        for input in &inputs {
            assert_eq!(repl.input(input), Outcome::Exit(0), "{}", text(&io.err));
        }
        assert_eq!(text(&io.out), "read first text\n");
        let mut before = String::new();
        for input in shown {
            assert_eq!(repl.input(input), Outcome::Exit(0), "{}", text(&io.err));
            before.push_str(&text(&io.out));
        }
        assert!(
            before.ends_with("\"first text\" : string\nResult.Ok(Option.Some(\"typed line\")) : Result[string?, ConsoleError]\n"),
            "{before}"
        );
        std::fs::write(&path, "second text").expect("writes");
        let calls = repl.session.host_calls();
        let rebuilt = repl.rebuild();
        assert_eq!(
            rebuilt,
            hd_run_wasmtime::Ran {
                kept: (1..=8).collect(),
                ..hd_run_wasmtime::Ran::default()
            }
        );
        assert_eq!(repl.session.host_calls(), calls, "a host call repeated");
        assert_eq!(text(&io.out), "");
        assert_eq!(text(&io.err), "");
        assert_eq!(journal_inputs(repl.session), (1..=8).collect::<Vec<_>>());
        let mut after = String::new();
        for input in shown {
            assert_eq!(repl.input(input), Outcome::Exit(0), "{}", text(&io.err));
            after.push_str(&text(&io.out));
        }
        assert_eq!(after, before);
        assert_eq!(journal_inputs(repl.session), (1..=11).collect::<Vec<_>>());
    });
    let _ = std::fs::remove_file(&path);
}

/// The run seed (#353, `std-hash.map.seed-replay`) is asked of the host
/// once and kept in runtime globals the inputs share, including globals
/// first needed by a later input. A map
/// an earlier input built is found after an input panics, which resets the
/// other runtime globals, and after a rebuild, which serves the run seed
/// from the journal and asks the host for nothing.
#[test]
fn a_string_keyed_map_is_found_after_a_panic_and_a_rebuild() {
    let inputs = [
        include_str!(
            "programs/repl/a_string_keyed_map_is_found_after_a_panic_and_a_rebuild_input_1.hd"
        ),
        include_str!(
            "programs/repl/a_string_keyed_map_is_found_after_a_panic_and_a_rebuild_input_2.hd"
        ),
        include_str!(
            "programs/repl/a_string_keyed_map_is_found_after_a_panic_and_a_rebuild_input_3.hd"
        ),
        include_str!("programs/repl/a_string_keyed_map_is_found_after_a_panic_and_a_rebuild.hd"),
        include_str!(
            "programs/repl/a_string_keyed_map_is_found_after_a_panic_and_a_rebuild_input_4.hd"
        ),
    ];
    let show = include_str!(
        "programs/repl/a_string_keyed_map_is_found_after_a_panic_and_a_rebuild_input_5.hd"
    );
    with_session(|session, io| {
        let mut repl = repl(session);
        let mut codes = Vec::new();
        for (index, input) in inputs.iter().enumerate() {
            codes.push(repl.input(input).status());
            let seed_calls = journal_shape(repl.session)
                .iter()
                .filter(|row| row.as_str() == "call hd:rt hash_seed")
                .count();
            assert_eq!(
                seed_calls,
                usize::from(index != 0),
                "map-free input needs none; map inputs reuse the recorded host seed"
            );
        }
        assert_eq!(codes, [0, 0, 0, 3, 0], "{}", text(&io.err));
        assert_eq!(text(&io.out), "12\n");
        let _ = text(&io.err);
        let calls = repl.session.host_calls();
        let rebuilt = repl.rebuild();
        assert!(rebuilt.dropped.is_empty(), "{rebuilt:?}");
        assert_eq!(repl.session.host_calls(), calls, "a host call repeated");
        assert_eq!(
            journal_shape(repl.session)
                .iter()
                .filter(|row| row.as_str() == "call hd:rt hash_seed")
                .count(),
            1,
            "rebuild replays the one seed request"
        );
        assert_eq!(text(&io.out), "");
        assert_eq!(repl.input(show), Outcome::Exit(0), "{}", text(&io.err));
        assert_eq!(text(&io.out), "2 1 2\n");
    });
}

/// A generic declaration does not instantiate its map body. Linking its
/// first later call must not move that entry's seed request into an earlier
/// input when the complete session is rebuilt and replayed.
#[test]
fn a_later_generic_map_call_keeps_its_seed_request_in_the_calling_input() {
    let declaration = include_str!(
        "programs/repl/a_later_generic_map_call_keeps_its_seed_request_in_the_calling_input.hd"
    );
    let call = "println(later::[i32](+7))\n";
    with_session(|session, io| {
        let mut repl = repl(session);
        assert_eq!(
            repl.input(declaration),
            Outcome::Exit(0),
            "{}",
            text(&io.err)
        );
        assert!(
            journal_shape(repl.session)
                .iter()
                .all(|row| row != "call hd:rt hash_seed"),
            "a declaration is map-free"
        );
        assert_eq!(repl.input(call), Outcome::Exit(0), "{}", text(&io.err));
        assert_eq!(text(&io.out), "1\n");
        let shape = journal_shape(repl.session);
        assert_eq!(
            shape
                .iter()
                .filter(|row| row.as_str() == "call hd:rt hash_seed")
                .count(),
            1
        );
        let calls = repl.session.host_calls();
        let rebuilt = repl.rebuild();
        assert!(rebuilt.dropped.is_empty(), "{rebuilt:?}");
        assert_eq!(
            repl.session.host_calls(),
            calls,
            "replay asks the host for no seed"
        );
        assert_eq!(
            journal_shape(repl.session),
            shape,
            "replay preserves the seed's input"
        );
        assert_eq!(text(&io.out), "");
        assert_eq!(repl.input(call), Outcome::Exit(0), "{}", text(&io.err));
        assert_eq!(text(&io.out), "1\n");
        assert_eq!(
            journal_shape(repl.session)
                .iter()
                .filter(|row| row.as_str() == "call hd:rt hash_seed")
                .count(),
            1
        );
    });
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

/// A long session: 60 inputs that each add to a binding, every tenth
/// showing it, each input built with every earlier one and run after
/// replaying them, then rebuilt from the journal. The build cache is
/// warm, as it is for `:reload` of unchanged inputs. Run it with
/// `cargo test -p hd_run_wasmtime long_session -- --nocapture` for the
/// times.
#[test]
fn a_long_session_rebuild_is_timed() {
    use std::time::Instant;
    let inputs: Vec<String> = (0..60)
        .map(|i| match i {
            0 => "let total = 0\n".to_owned(),
            i if i % 10 == 0 => "total\n".to_owned(),
            i => format!("total = total + {i}\n"),
        })
        .collect();
    with_session(|session, io| {
        let mut repl = repl(session);
        let started = Instant::now();
        for input in &inputs {
            assert_eq!(repl.input(input), Outcome::Exit(0), "{}", text(&io.err));
        }
        let live = started.elapsed();
        let shown = text(&io.out);
        let calls = repl.session.host_calls();
        let started = Instant::now();
        let rebuilt = repl.rebuild();
        let took = started.elapsed();
        assert_eq!(rebuilt.kept.len(), 60);
        assert!(rebuilt.dropped.is_empty(), "{:?}", rebuilt.reason);
        assert_eq!(repl.session.host_calls(), calls);
        assert_eq!(text(&io.err), "");
        assert_eq!(repl.input("total\n"), Outcome::Exit(0));
        let total: usize = (1..60).filter(|i| i % 10 != 0).sum();
        assert_eq!(text(&io.out), format!("{total} : usize\n"));
        assert_eq!(shown.lines().count(), 5);
        println!("60 inputs: built and run in {live:?}; rebuilt from the journal in {took:?}");
    });
}

/// A module's init runs in the first input that uses the module. A binding
/// that a later input is the first to read has its value there too, a
/// constant's as a computed one's (`module.init.constant`), and an input
/// after that reads what earlier ones wrote.
#[test]
fn a_constant_first_read_by_a_later_input_has_its_value() {
    with_session(|session, io| {
        let mut repl = repl(session);
        repl.files.insert(
            "limits.hd",
            include_str!("programs/repl/a_constant_first_read_by_a_later_input_module.hd"),
        );
        let first = include_str!("programs/repl/a_constant_first_read_by_a_later_input_1.hd");
        let read = include_str!("programs/repl/a_constant_first_read_by_a_later_input_2.hd");
        assert_eq!(repl.input(first), Outcome::Exit(0), "{}", text(&io.err));
        text(&io.out);
        for calls in [6, 7] {
            assert_eq!(repl.input(read), Outcome::Exit(0), "{}", text(&io.err));
            assert_eq!(
                text(&io.out),
                format!("70000 true limits 2 4 4294967295 140000 {calls}\n")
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

/// Old input code is bounded by live execution state, rather than by the
/// number of inputs. The binding is deliberately outside the base module:
/// it must survive reclamation of its defining instance as a host global.
#[test]
fn completed_execution_epochs_do_not_accumulate_in_a_long_session() {
    with_session(|session, io| {
        let mut repl = repl(session);
        // Prime the binding helper too: a module that defines reusable
        // code correctly survives, unlike the next binding-only epoch.
        for input in ["+0\n", "let primer = +0\n"] {
            assert_eq!(repl.input(input), Outcome::Exit(0), "{}", text(&io.err));
        }
        text(&io.out);
        let primed = repl.session.retention();
        assert!(primed.is_ok(), "primed retention: {primed:?}");
        assert_eq!(
            repl.input("let total = +0\n"),
            Outcome::Exit(0),
            "{}",
            text(&io.err)
        );
        let binding = repl.session.retention();
        assert!(binding.is_ok(), "binding retention: {binding:?}");
        assert_eq!(
            binding.unwrap_or_default().kept_modules,
            primed.unwrap_or_default().kept_modules,
            "the binding epoch must be reclaimable"
        );
        let mut first_budget = None;
        let mut peak_instances = 0;
        for input in 1..=1000 {
            assert_eq!(
                repl.input("total += +1\n"),
                Outcome::Exit(0),
                "{}",
                text(&io.err)
            );
            let held = repl.session.retention();
            assert!(
                held.is_ok(),
                "session retention after input {input}: {held:?}"
            );
            let held = held.unwrap_or_default();
            assert_eq!(
                held.shared_extensions, 0,
                "extension pinned outside the Store: {held:?}"
            );
            assert!(
                held.dead_bytes < held.live_bytes,
                "overdue compaction: {held:?}"
            );
            assert!(held.minimum_module_bytes > 0, "{held:?}");
            let budget = held.kept_modules + held.live_bytes.div_ceil(held.minimum_module_bytes);
            assert!(held.instances <= budget, "input {input}: {held:?}");
            assert_eq!(held.instances, held.modules, "input {input}: {held:?}");
            peak_instances = peak_instances.max(held.instances);
            if input == 100 {
                first_budget = Some(budget);
            }
            if input == 1000 {
                assert!(held.compactions > 0, "no Store was reclaimed: {held:?}");
                assert!(
                    held.snapshot_bytes < held.live_bytes,
                    "not sparse: {held:?}"
                );
                assert!(
                    first_budget.is_some_and(|first| peak_instances <= first),
                    "retention grew with input count: first={first_budget:?}, peak={peak_instances}, {held:?}"
                );
            }
        }
        assert_eq!(repl.input("total\n"), Outcome::Exit(0), "{}", text(&io.err));
        assert_eq!(text(&io.out), "1000 : i32\n");
        assert_eq!(text(&io.err), "");
    });
}

/// An input that panicked stays in the session program, hidden from
/// later inputs, and a rebuild replays it: its change to an earlier value
/// survives (`cli.repl.panic.mutations`).
#[test]
fn a_rebuild_replays_a_panicked_input() {
    let inputs = [
        ("let mut log: List[string] = []\n", 0),
        (
            include_str!("programs/repl/a_rebuild_replays_a_panicked_input.hd"),
            3,
        ),
        ("log.push(\"b\")\n", 0),
        ("log.len()\n", 0),
    ];
    with_session(|session, io| {
        let mut repl = repl(session);
        for (input, status) in inputs {
            assert_eq!(repl.input(input).status(), status);
        }
        assert_eq!(text(&io.out), "2 : usize\n");
        assert_eq!(
            text(&io.err),
            "panic: index-out-of-bounds: list index out of bounds\n"
        );
        assert_eq!(repl.rebuild().kept, [1, 2, 3, 4]);
        assert_eq!(repl.input("log.join(\", \")\n"), Outcome::Exit(0));
        assert_eq!(text(&io.out), "\"a, b\" : string\n");
        assert_eq!(text(&io.err), "");
    });
}

/// The session inputs that declare a `run!` over the `Process` provider.
#[cfg(unix)]
const PROCESS_INPUTS: [&str; 2] = [
    "use std.process.{Command, Process, ProcessError, ProcessOutput}\n",
    include_str!("programs/repl/process_inputs.hd"),
];

/// A private temporary path for a session test's fixture.
#[cfg(unix)]
fn fixture_path(label: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "hd-session-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("the clock is past the epoch")
            .as_nanos()
    ))
}

/// `cli.repl.cancel` and `std-process.cancel`: a Stop while an input
/// waits on `run!` cancels the input at once, and the child is killed
/// and reaped.
#[cfg(unix)]
#[test]
fn a_stop_during_run_cancels_the_input_and_kills_the_child() {
    use rustix::io::Errno;
    use rustix::process::{Pid, Signal, kill_process, test_kill_process};
    use std::time::{Duration, Instant};
    let path = fixture_path("stop-run");
    let input = format!(
        "x := run!(\"/bin/sh\", [\"-c\", \"echo $$ > {}; exec sleep 30\"])\n",
        path.display()
    );
    let mut child = None;
    with_session(|session, io| {
        let stopper = session.stopper();
        let mut repl = repl(session);
        for input in PROCESS_INPUTS {
            assert_eq!(repl.input(input), Outcome::Exit(0), "{}", text(&io.err));
        }
        let built = repl.build(&input);
        // Stop once the input waits and the child has started.
        let pid = {
            let path = path.clone();
            move || {
                std::fs::read_to_string(&path)
                    .ok()
                    .and_then(|pid| pid.trim().parse::<i32>().ok())
                    .filter(|pid| *pid > 1)
                    .and_then(Pid::from_raw)
            }
        };
        let stopping = {
            let (stopper, pid) = (stopper.clone(), pid.clone());
            std::thread::spawn(move || {
                let until = Instant::now() + Duration::from_secs(10);
                while !(stopper.waiting() && pid().is_some()) && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(1));
                }
                stopper.stop();
            })
        };
        let started = Instant::now();
        let outcome = repl.run(built);
        let took = started.elapsed();
        stopping.join().expect("the stopping thread");
        child = pid();
        assert_eq!(outcome, Outcome::Stopped);
        assert_eq!(text(&io.err), "cancelled\n");
        assert!(
            took < Duration::from_secs(10),
            "the cancel waited: {took:?}"
        );
        assert!(!repl.session.pending(), "the run is still pending");
    });
    let _ = std::fs::remove_file(&path);
    let child = child.expect("the child started");
    let until = Instant::now() + Duration::from_secs(10);
    let mut gone = false;
    while !gone && Instant::now() < until {
        gone = test_kill_process(child) == Err(Errno::SRCH);
        std::thread::sleep(Duration::from_millis(5));
    }
    if !gone {
        let _ = kill_process(child, Signal::KILL);
    }
    assert!(gone, "the child outlived the cancel");
}

/// `cli.repl.host.once`: a rebuilt session serves `run!` from its journal
/// and spawns nothing: the child's one line in the file stays one line,
/// and the output shown later is the first run's.
#[cfg(unix)]
#[test]
fn a_rebuilt_session_runs_no_child_again() {
    let path = fixture_path("rebuild-run");
    let script = format!("printf ran >> {}; printf out", path.display());
    let mut inputs: Vec<String> = PROCESS_INPUTS.iter().map(|s| (*s).to_owned()).collect();
    inputs.push(format!(
        "out := run!(\"/bin/sh\", [\"-c\", {}])\n",
        hd_string(&script)
    ));
    inputs.push("out\n".to_owned());
    with_session(|session, io| {
        let mut repl = repl(session);
        for input in &inputs {
            assert_eq!(repl.input(input), Outcome::Exit(0), "{}", text(&io.err));
        }
        assert_eq!(
            std::fs::read_to_string(&path).expect("the child ran"),
            "ran"
        );
        let shown = text(&io.out);
        assert!(shown.contains("stdout: \"out\""), "{shown}");
        let calls = repl.session.host_calls();
        let rebuilt = repl.rebuild();
        assert_eq!(
            rebuilt,
            hd_run_wasmtime::Ran {
                kept: (1..=4).collect(),
                ..hd_run_wasmtime::Ran::default()
            }
        );
        assert_eq!(repl.session.host_calls(), calls, "a host call repeated");
        assert_eq!(std::fs::read_to_string(&path).expect("reads"), "ran");
        assert_eq!(text(&io.out), "", "a replayed input printed again");
        assert_eq!(repl.input("out\n"), Outcome::Exit(0), "{}", text(&io.err));
        assert_eq!(text(&io.out), shown);
    });
    let _ = std::fs::remove_file(&path);
}

/// `cli.repl.cancel` and `std-host.op.wait`: a Stop while an input waits
/// on `accept!` cancels the input at once.
#[test]
fn a_stop_during_accept_cancels_the_input() {
    use std::time::{Duration, Instant};
    let inputs = [
        "use std.net.{Net, NetError}\n".to_owned(),
        include_str!("programs/repl/a_stop_during_accept_cancels_the_input.hd").to_owned(),
    ];
    with_session(|session, io| {
        let stopper = session.stopper();
        let mut repl = repl(session);
        for input in &inputs {
            assert_eq!(repl.input(input), Outcome::Exit(0), "{}", text(&io.err));
        }
        let built = repl.build("x := accept_one!(0)\n");
        let stopping = {
            let stopper = stopper.clone();
            std::thread::spawn(move || {
                let until = Instant::now() + Duration::from_secs(10);
                while !stopper.waiting() && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(1));
                }
                stopper.stop();
            })
        };
        let started = Instant::now();
        let outcome = repl.run(built);
        let took = started.elapsed();
        stopping.join().expect("the stopping thread");
        assert_eq!(outcome, Outcome::Stopped);
        assert_eq!(text(&io.err), "cancelled\n");
        assert!(
            took < Duration::from_secs(10),
            "the cancel waited: {took:?}"
        );
        assert!(!repl.session.pending(), "the accept is still pending");
    });
}

/// `cli.repl.host.once`: a rebuilt session serves `connect!` and `read!`
/// from its journal and makes no network call: the server sees one
/// connection, and the output shown later is the first run's.
#[test]
fn a_rebuilt_session_makes_no_network_call() {
    use std::io::Write;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let server = std::net::TcpListener::bind("127.0.0.1:0").expect("binds");
    let port = server.local_addr().expect("an address").port();
    let connections = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&connections);
    // Detached: it waits in `accept` until the test binary ends.
    std::thread::spawn(move || {
        for mut stream in server.incoming().flatten() {
            counted.fetch_add(1, Ordering::SeqCst);
            let _ = stream.write_all(b"hi");
        }
    });
    let inputs = [
        "use std.net.{Net, NetError}\n".to_owned(),
        include_str!("programs/repl/a_rebuilt_session_makes_no_network_call.hd").to_owned(),
        format!("out := fetch!({port})\n"),
        "out\n".to_owned(),
    ];
    with_session(|session, io| {
        let mut repl = repl(session);
        for input in &inputs {
            assert_eq!(repl.input(input), Outcome::Exit(0), "{}", text(&io.err));
        }
        let shown = text(&io.out);
        assert!(shown.contains("\"read 2\""), "{shown}");
        assert_eq!(connections.load(Ordering::SeqCst), 1);
        let calls = repl.session.host_calls();
        let rebuilt = repl.rebuild();
        assert_eq!(
            rebuilt,
            hd_run_wasmtime::Ran {
                kept: (1..=4).collect(),
                ..hd_run_wasmtime::Ran::default()
            }
        );
        assert_eq!(repl.session.host_calls(), calls, "a host call repeated");
        assert_eq!(connections.load(Ordering::SeqCst), 1, "connected again");
        assert_eq!(text(&io.out), "", "a replayed input printed again");
        assert_eq!(repl.input("out\n"), Outcome::Exit(0), "{}", text(&io.err));
        assert_eq!(text(&io.out), shown);
    });
}

/// The session inputs that declare `fetch!` over the `Http` provider and
/// `nap!`, a 100 ms sleep.
const HTTP_INPUTS: [&str; 3] = [
    include_str!("programs/repl/http_inputs_1.hd"),
    include_str!("programs/repl/http_inputs_2.hd"),
    include_str!("programs/repl/http_inputs_3.hd"),
];

/// A server that reads one request and then answers nothing: it reports
/// when the request arrived, then whether the client closed the
/// connection within 10 s.
fn silent_server() -> (
    String,
    std::sync::mpsc::Receiver<()>,
    std::thread::JoinHandle<bool>,
) {
    use std::io::Read;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("binds");
    let url = format!("http://{}/", listener.local_addr().expect("an address"));
    let (arrived, arrival) = std::sync::mpsc::channel();
    let server = std::thread::spawn(move || {
        let (mut peer, _) = listener.accept().expect("accepts");
        peer.set_read_timeout(Some(std::time::Duration::from_secs(10)))
            .expect("sets a timeout");
        let mut request = Vec::new();
        while !request.windows(4).any(|bytes| bytes == b"\r\n\r\n") {
            let mut bytes = [0; 1024];
            match peer.read(&mut bytes) {
                Ok(0) | Err(_) => return false,
                Ok(count) => request.extend_from_slice(&bytes[..count]),
            }
        }
        let _ = arrived.send(());
        matches!(peer.read(&mut [0; 1]), Ok(0))
    });
    (url, arrival, server)
}

/// `std-http.send.cancel` and `std-http.send.cancel.close`: a `race!` of
/// `send!` against a 100 ms sleep ends with the sleep, and the server
/// reads the end of the connection. The request's own timeout is 30 s.
#[test]
fn a_race_ends_a_send_at_its_timeout_and_closes_the_connection() {
    use std::time::{Duration, Instant};
    let (url, _arrival, server) = silent_server();
    with_session(|session, io| {
        let mut repl = repl(session);
        for input in HTTP_INPUTS {
            assert_eq!(repl.input(input), Outcome::Exit(0), "{}", text(&io.err));
        }
        let built = repl.build(&format!("race!(fetch(\"{url}\"), nap())\n"));
        let started = Instant::now();
        assert_eq!(repl.run(built), Outcome::Exit(0), "{}", text(&io.err));
        let took = started.elapsed();
        assert_eq!(text(&io.out), "\"timeout\" : string\n");
        assert!(took < Duration::from_secs(5), "the race waited: {took:?}");
    });
    assert!(
        server.join().expect("the server"),
        "the connection stayed open"
    );
}

/// `std-host.op.wait`: `join!` of two `send!` to a server that answers
/// only once both requests have arrived. One request after the other
/// would reach its 10 s timeout instead.
#[test]
fn all_sends_two_requests_at_the_same_time() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("binds");
    let url = format!("http://{}/", listener.local_addr().expect("an address"));
    let server = std::thread::spawn(move || {
        let mut peers = Vec::new();
        for _ in 0..2 {
            let (mut peer, _) = listener.accept().expect("accepts");
            peer.set_read_timeout(Some(std::time::Duration::from_secs(10)))
                .expect("sets a timeout");
            let mut request = Vec::new();
            while !request.windows(4).any(|bytes| bytes == b"\r\n\r\n") {
                let mut bytes = [0; 1024];
                let count = peer.read(&mut bytes).expect("reads");
                assert_ne!(count, 0, "the request arrives whole");
                request.extend_from_slice(&bytes[..count]);
            }
            peers.push(peer);
        }
        for mut peer in peers {
            peer.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                .expect("writes");
        }
    });
    with_session(|session, io| {
        let mut repl = repl(session);
        for input in HTTP_INPUTS {
            assert_eq!(repl.input(input), Outcome::Exit(0), "{}", text(&io.err));
        }
        assert_eq!(
            repl.input(
                &include_str!("programs/repl/all_sends_two_requests_at_the_same_time.hd")
                    .replace("__HTTP_URL__", &url)
            ),
            Outcome::Exit(0),
            "{}",
            text(&io.err)
        );
        assert_eq!(
            repl.input("join!(timed(), timed())\n"),
            Outcome::Exit(0),
            "{}",
            text(&io.err)
        );
        assert_eq!(
            text(&io.out),
            "(\"status 200\", \"status 200\") : (string, string)\n"
        );
    });
    server.join().expect("the server");
}

/// `cli.repl.cancel` and `std-http.send.cancel.close`: a Stop while an
/// input waits on `send!` cancels the input at once, and the server reads
/// the end of the connection.
#[test]
fn a_stop_during_send_cancels_the_input_and_closes_the_connection() {
    use std::time::{Duration, Instant};
    let (url, arrival, server) = silent_server();
    with_session(|session, io| {
        let stopper = session.stopper();
        let mut repl = repl(session);
        for input in HTTP_INPUTS {
            assert_eq!(repl.input(input), Outcome::Exit(0), "{}", text(&io.err));
        }
        let built = repl.build(&format!("x := fetch!(\"{url}\")\n"));
        let stopping = {
            let stopper = stopper.clone();
            std::thread::spawn(move || {
                let arrived = arrival.recv_timeout(Duration::from_secs(10)).is_ok();
                let until = Instant::now() + Duration::from_secs(10);
                while !stopper.waiting() && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(1));
                }
                stopper.stop();
                arrived
            })
        };
        let started = Instant::now();
        let outcome = repl.run(built);
        let took = started.elapsed();
        assert!(stopping.join().expect("the stopping thread"), "no request");
        assert_eq!(outcome, Outcome::Stopped);
        assert_eq!(text(&io.err), "cancelled\n");
        assert!(
            took < Duration::from_secs(10),
            "the cancel waited: {took:?}"
        );
        assert!(!repl.session.pending(), "the send is still pending");
    });
    assert!(
        server.join().expect("the server"),
        "the connection stayed open"
    );
}

/// `cli.repl.host.once`: a rebuilt session serves `send!` from its journal
/// and makes no request: the server sees one, and the output shown later
/// is the first run's.
#[test]
fn a_rebuilt_session_sends_no_request_again() {
    use std::io::{Read, Write};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("binds");
    let url = format!("http://{}/", listener.local_addr().expect("an address"));
    let requests = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&requests);
    // Detached: it waits in `accept` until the test binary ends.
    std::thread::spawn(move || {
        for mut peer in listener.incoming().flatten() {
            counted.fetch_add(1, Ordering::SeqCst);
            let _ = peer.set_read_timeout(Some(std::time::Duration::from_secs(5)));
            let _ = peer.read(&mut [0; 4096]);
            let _ = peer.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi");
        }
    });
    let mut inputs: Vec<String> = HTTP_INPUTS.iter().map(|s| (*s).to_owned()).collect();
    inputs.push(format!("out := fetch!(\"{url}\")\n"));
    inputs.push("out\n".to_owned());
    with_session(|session, io| {
        let mut repl = repl(session);
        for input in &inputs {
            assert_eq!(repl.input(input), Outcome::Exit(0), "{}", text(&io.err));
        }
        let shown = text(&io.out);
        assert!(shown.contains("\"status 200\""), "{shown}");
        assert_eq!(requests.load(Ordering::SeqCst), 1);
        let calls = repl.session.host_calls();
        let rebuilt = repl.rebuild();
        assert_eq!(
            rebuilt,
            hd_run_wasmtime::Ran {
                kept: (1..=5).collect(),
                ..hd_run_wasmtime::Ran::default()
            }
        );
        assert_eq!(repl.session.host_calls(), calls, "a host call repeated");
        assert_eq!(requests.load(Ordering::SeqCst), 1, "sent again");
        assert_eq!(text(&io.out), "", "a replayed input printed again");
        assert_eq!(repl.input("out\n"), Outcome::Exit(0), "{}", text(&io.err));
        assert_eq!(text(&io.out), shown);
    });
}

#[cfg(unix)]
const FS_INPUTS: [&str; 3] = [
    include_str!("programs/repl/fs_inputs_1.hd"),
    include_str!("programs/repl/fs_inputs_2.hd"),
    include_str!("programs/repl/fs_inputs_3.hd"),
];

/// A FIFO in a private directory, removed with the guard.
#[cfg(unix)]
struct Fifo(std::path::PathBuf);

#[cfg(unix)]
impl Fifo {
    fn new(label: &str) -> Self {
        let path = fixture_path(label);
        crate::test_fifo::make(&path);
        Self(path)
    }

    fn write(&self, bytes: &[u8]) {
        write_fifo(&self.0, bytes);
    }
}

/// Opens the FIFO for writing, as a writer that lets a waiting read go
/// on, and writes `bytes`.
#[cfg(unix)]
fn write_fifo(path: &std::path::Path, bytes: &[u8]) {
    use std::io::Write;
    let mut writer = std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .expect("opens the writer");
    writer.write_all(bytes).expect("writes");
}

#[cfg(unix)]
impl Drop for Fifo {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// `std-fs.special-file` and `std-host.op.wait`: a `race!` of a read of a
/// FIFO nobody writes against a 100 ms sleep ends with the sleep. The
/// read's thread lingers (`std-fs.special-file.deadline`) until a writer
/// closes the FIFO.
#[cfg(unix)]
#[test]
fn a_race_ends_a_fifo_read_at_the_sleep() {
    use std::time::{Duration, Instant};
    let fifo = Fifo::new("race-fifo");
    with_session(|session, io| {
        let mut repl = repl(session);
        for input in FS_INPUTS {
            assert_eq!(repl.input(input), Outcome::Exit(0), "{}", text(&io.err));
        }
        let built = repl.build(&format!("race!(slurp({}), nap())\n", hd_path(&fifo.0)));
        let started = Instant::now();
        assert_eq!(repl.run(built), Outcome::Exit(0), "{}", text(&io.err));
        let took = started.elapsed();
        assert_eq!(text(&io.out), "\"timeout\" : string\n");
        assert!(took < Duration::from_secs(3), "the race waited: {took:?}");
        assert!(!repl.session.pending(), "the read is still pending");
    });
    // The abandoned read opens the FIFO: a writer lets its thread end.
    fifo.write(b"");
}

/// `std-fs.special-file`: a read of a FIFO with a writer reads all that
/// the writer sends, though it arrives after the read started.
#[cfg(unix)]
#[test]
fn a_fifo_read_with_a_writer_reads_everything_in_a_session() {
    let fifo = Fifo::new("read-fifo");
    let path = fifo.0.clone();
    let writer = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(200));
        write_fifo(&path, &vec![b'x'; 200_000]);
    });
    with_session(|session, io| {
        let mut repl = repl(session);
        for input in FS_INPUTS {
            assert_eq!(repl.input(input), Outcome::Exit(0), "{}", text(&io.err));
        }
        let shown = repl.input(&format!("slurp!({})\n", hd_path(&fifo.0)));
        assert_eq!(shown, Outcome::Exit(0), "{}", text(&io.err));
        assert_eq!(text(&io.out), "\"read 200000\" : string\n");
    });
    writer.join().expect("the writer");
}

/// `cli.repl.cancel`: a Stop while an input waits on a FIFO read cancels
/// the input at once.
#[cfg(unix)]
#[test]
fn a_stop_during_a_fifo_read_cancels_the_input() {
    use rustix::fs::{Mode, OFlags, open};
    use rustix::io::Errno;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    let fifo = Fifo::new("stop-fifo");
    let path = fifo.0.clone();
    let (completed, completion) = mpsc::sync_channel(1);
    // with_session joins its scoped thread. Keep that join off the test
    // thread so even a broken stop/wake path fails within a bounded wait.
    let session_thread = std::thread::spawn(move || {
        let result = std::panic::catch_unwind(|| {
            with_session(|session, io| {
                let stopper = session.stopper();
                let mut repl = repl(session);
                for input in FS_INPUTS {
                    assert_eq!(repl.input(input), Outcome::Exit(0), "{}", text(&io.err));
                }
                let built = repl.build(&format!("x := slurp!({})\n", hd_path(&path)));
                let (finished, finish) = mpsc::sync_channel(1);
                let stopping = std::thread::spawn(move || {
                    let until = Instant::now() + Duration::from_secs(10);
                    // NONBLOCK succeeds only when a reader has opened (or
                    // is opening) the FIFO. A parked reactor alone does not
                    // prove the offloaded read has started.
                    let writer = loop {
                        match open(
                            &path,
                            OFlags::WRONLY | OFlags::NONBLOCK | OFlags::CLOEXEC,
                            Mode::empty(),
                        ) {
                            Ok(writer) => break writer,
                            Err(Errno::NXIO | Errno::INTR) if Instant::now() < until => {
                                std::thread::sleep(Duration::from_millis(1));
                            }
                            Err(error) => panic!("FIFO reader did not open: {error}"),
                        }
                    };
                    while !stopper.waiting() && Instant::now() < until {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    let waiting = stopper.waiting();
                    stopper.stop();
                    // Keep the writer open so EOF cannot win the race with
                    // cancellation. On failure, release it after five seconds
                    // so the abandoned blocking read can still finish.
                    let cancelled = finish.recv_timeout(Duration::from_secs(5)).is_ok();
                    drop(writer);
                    (waiting, cancelled)
                });
                let started = Instant::now();
                let outcome = repl.run(built);
                let took = started.elapsed();
                let _ = finished.send(());
                let (waiting, cancelled) = stopping.join().expect("the stopping thread");
                assert!(waiting, "the session did not wait on the FIFO read");
                assert!(
                    cancelled,
                    "the read ended only after releasing the FIFO writer"
                );
                assert_eq!(outcome, Outcome::Stopped);
                assert_eq!(text(&io.err), "cancelled\n");
                assert!(
                    took < Duration::from_secs(10),
                    "the cancel waited: {took:?}"
                );
                assert!(!repl.session.pending(), "the read is still pending");
            });
        });
        let _ = completed.send(result);
    });
    let result = completion
        .recv_timeout(Duration::from_secs(30))
        .expect("FIFO cancellation test did not finish within 30 seconds");
    session_thread.join().expect("the session supervisor");
    if let Err(panic) = result {
        std::panic::resume_unwind(panic);
    }
}

/// `cli.repl.host.once`: a rebuilt session serves a FIFO read from its
/// journal: the writer is gone, and the read neither waits nor opens the
/// FIFO again.
#[cfg(unix)]
#[test]
fn a_rebuilt_session_reads_no_fifo_again() {
    let fifo = Fifo::new("rebuild-fifo");
    let path = fifo.0.clone();
    let writer = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(100));
        write_fifo(&path, b"journaled");
    });
    let mut inputs: Vec<String> = FS_INPUTS.iter().map(|s| (*s).to_owned()).collect();
    inputs.push(format!("out := slurp!({})\n", hd_path(&fifo.0)));
    inputs.push("out\n".to_owned());
    with_session(|session, io| {
        let mut repl = repl(session);
        for input in &inputs {
            assert_eq!(repl.input(input), Outcome::Exit(0), "{}", text(&io.err));
        }
        let shown = text(&io.out);
        assert!(shown.contains("\"read 9\""), "{shown}");
        let calls = repl.session.host_calls();
        let rebuilt = repl.rebuild();
        assert_eq!(
            rebuilt,
            hd_run_wasmtime::Ran {
                kept: (1..=5).collect(),
                ..hd_run_wasmtime::Ran::default()
            }
        );
        assert_eq!(repl.session.host_calls(), calls, "a host call repeated");
        assert_eq!(text(&io.out), "", "a replayed input printed again");
        assert_eq!(repl.input("out\n"), Outcome::Exit(0), "{}", text(&io.err));
        assert_eq!(text(&io.out), shown);
    });
    writer.join().expect("the writer");
}

fn build_linked_input(
    files: &hd_project::MemorySources,
    store: &hd_cache::MemoryStore,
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
            let store = hd_cache::MemoryStore::default();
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
            let store = hd_cache::MemoryStore::default();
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
            let store = hd_cache::MemoryStore::default();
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
        let store = hd_cache::MemoryStore::default();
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
            let store = hd_cache::MemoryStore::default();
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
