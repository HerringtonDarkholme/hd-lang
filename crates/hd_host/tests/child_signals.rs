//! Child exits must not kill a process that runs Wasm (#160).
//!
//! tokio's process driver installs a SIGCHLD handler for `Process.run!`.
//! A process-directed signal goes to one thread that does not block it,
//! the first such thread in the kernel's list on macOS. A thread that an
//! engine starts and that aborts when a handled signal interrupts its wait,
//! as Wasmtime's Mach-port exception thread did, would make any child exit
//! (or Ctrl-C) abort the process.
//!
//! This binary has no test harness, so it owns every thread. The main
//! thread creates the engine first, so a helper thread of the engine, if any,
//! starts with nothing blocked. Then the main thread blocks SIGCHLD, and
//! every later thread inherits that, except one receiver that unblocks it.
//! A helper thread that can take a signal then gets each SIGCHLD before the
//! receiver does. With the fix there is no such thread: the receiver takes
//! every SIGCHLD and the children are reaped.

#[cfg(unix)]
#[path = "support/mod.rs"]
mod support;

#[cfg(unix)]
fn main() {
    use std::time::Duration;

    use hd_host::internals::{abi::ProcessOutput, codec};
    use hd_host::{EngineConfig, NativeEngine, run_captured};
    use hd_run::{Grants, HostSetup, Limit, Limits};
    use nix::sys::signal::{SigSet, Signal};

    const CHILDREN: usize = 200;

    NativeEngine::new(EngineConfig::default()).expect("engine");
    let mut sigchld = SigSet::empty();
    sigchld.add(Signal::SIGCHLD);
    sigchld.thread_block().expect("block SIGCHLD");
    std::thread::spawn(move || {
        sigchld.thread_unblock().expect("unblock SIGCHLD");
        loop {
            std::thread::park();
        }
    });
    // The receiver unblocks before any child starts.
    std::thread::sleep(Duration::from_millis(50));

    let mut p = support::Program::new();
    let run_true = codec::encode(&support::process_wire::command("true"));
    let success: Result<ProcessOutput, hd_host::internals::abi::ProcessError> = Ok(ProcessOutput {
        stdout: String::new(),
        stderr: String::new(),
        status: 0,
        signal: None,
        program: "true".into(),
    });
    let expected_result = codec::encode(&success);
    for _ in 0..CHILDREN {
        // Ok, empty stdout and stderr, status 0, program "true".
        p.call_waiting(
            "hd:Process",
            "run",
            run_true.done(),
            expected_result.done().to_vec(),
        );
    }
    let (wasm, expected) = p.finish(7);
    let setup = HostSetup {
        grants: Grants::with_limits(vec![(
            "Process".into(),
            Limit::Entries(vec!["true".into()]),
        )]),
        limits: Limits::default(),
        args: vec![],
        program: String::new(),
    };
    let ran = run_captured(EngineConfig::default(), &wasm, &setup).expect("run");
    assert_eq!(String::from_utf8_lossy(&ran.stderr), expected);
    assert_eq!(ran.stdout, b"core-parity\n");
    assert_eq!(ran.status, 7);
    println!("child_signals: {CHILDREN} children reaped");
}

#[cfg(not(unix))]
fn main() {}
