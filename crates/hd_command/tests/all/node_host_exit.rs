//! The Node host (`host/run.ts`) exits once `main` returns, and enforces
//! `--time-limit` (`cli.limit.time`) while the program computes or waits on
//! a host operation (#161).
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use hd_testkit::Scratch;

const TIME_PANIC: &[u8] = b"panic: time-limit: the program exceeded its time limit\n";

fn host() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../host/run.ts")
}

fn hd(dir: &Path) -> Command {
    crate::hd_cmd(dir, &dir.join("cache"))
}

/// Waits for `child` at most `limit`; a child still running is killed and
/// fails the test.
fn finish(mut child: Child, limit: Duration, what: &str) -> Output {
    let until = Instant::now() + limit;
    loop {
        if child.try_wait().unwrap().is_some() {
            return child.wait_with_output().unwrap();
        }
        if Instant::now() >= until {
            let _ = child.kill();
            let output = child.wait_with_output().unwrap();
            panic!("{what} did not exit within {limit:?}: {output:?}");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn spawn(mut command: Command, stdin: Stdio) -> Child {
    command
        .stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

/// Builds `source` as the package `name` for V8 and returns its Wasm.
fn build(dir: &Path, name: &str, source: &str) -> PathBuf {
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("hd.toml"),
        format!("[package]\nname = \"{name}\"\n\n[capabilities]\nConsole = true\nConsoleInput = true\nFsRead = true\nNet = true\nProcess = true\n\n[dev-capabilities]\nClock = true\n"),
    )
    .unwrap();
    std::fs::write(dir.join("src/main.hd"), source).unwrap();
    let mut command = hd(dir);
    command.args(["build", "--engine", "node"]);
    let output = finish(
        spawn(command, Stdio::null()),
        Duration::from_mins(2),
        "hd build",
    );
    assert!(output.status.success(), "{output:?}");
    dir.join(format!("build/debug/{name}.wasm"))
}

#[test]
fn node_host_exits_after_main_returns_every_time() {
    let dir = Scratch::new(env!("CARGO_TARGET_TMPDIR"), "node-exit-loop");
    let wasm = build(
        &dir,
        "exits",
        include_str!("programs/node_host_exit/node_host_exits_after_main_returns_every_time.hd"),
    );
    // With a time limit, the instance runs in a worker thread.
    let limited = dir.join("limited.json");
    std::fs::write(&limited, "{\"timeLimitMs\":60000}").unwrap();
    for round in 0..40 {
        let mut command = hd_testkit::node::command();
        command.arg(host()).arg(&wasm);
        if round % 2 == 1 {
            command.arg(&limited);
        }
        let output = finish(
            spawn(command, Stdio::null()),
            Duration::from_secs(30),
            "the Node host",
        );
        assert!(output.status.success(), "round {round}: {output:?}");
        assert_eq!(output.stdout, b"done\n", "round {round}");
        assert_eq!(output.stderr, b"", "round {round}");
    }
}

#[test]
fn node_time_limit_interrupts_busy_init() {
    let dir = Scratch::new(env!("CARGO_TARGET_TMPDIR"), "node-busy-init");
    std::fs::write(
        dir.join("main.wasm"),
        super::resource_limits::module(&[0x03, 0x40, 0x0c, 0, 0x0b]),
    )
    .unwrap();
    let mut command = hd(&dir);
    command.args(["--engine=node", "--time-limit=300ms", "main.wasm"]);
    let output = finish(spawn(command, Stdio::null()), Duration::from_secs(20), "hd");
    assert_eq!(output.status.code(), Some(3), "{output:?}");
    assert_eq!(output.stderr, TIME_PANIC);
}

/// Supervision must work while Wasm computes as well as while the host waits.
/// Killing only the launcher cannot rely on a destructor or a guest callback.
#[cfg(any(unix, windows))]
#[test]
fn node_does_not_outlive_its_cli_parent() {
    #[cfg(unix)]
    use nix::sys::signal::{Signal, kill, killpg};
    #[cfg(unix)]
    use nix::unistd::{Pid, getpgid};
    use std::io::{BufRead as _, BufReader, Read as _};
    #[cfg(unix)]
    use std::os::unix::process::CommandExt as _;
    use std::sync::mpsc;
    let dir = Scratch::new(env!("CARGO_TARGET_TMPDIR"), "node-parent-lifetime");
    std::fs::write(
        dir.join("lifetime.hd"),
        include_str!("programs/node_host_exit/parent_lifetime.hd"),
    )
    .unwrap();
    let temporary = dir.join("tmp");
    std::fs::create_dir_all(&temporary).unwrap();
    #[cfg(unix)]
    let modes = ["exit", "wait", "busy", "group", "stopped"].as_slice();
    #[cfg(windows)]
    let modes = ["exit", "wait", "busy"].as_slice();
    for &mode in modes {
        let mut command = hd(&dir);
        command
            .args(["--engine=node", "lifetime.hd", "--", mode])
            .env("TMPDIR", &temporary)
            .env("TMP", &temporary)
            .env("TEMP", &temporary);
        #[cfg(unix)]
        command.process_group(0);
        let mut child = spawn(command, Stdio::null());
        // The liveness deadline below owns the pipe reads. Waiting for the
        // launcher alone must not block on a surviving descendant's pipes.
        let stderr = child.stderr.take().unwrap();
        let diagnostics = std::thread::spawn(move || std::io::read_to_string(stderr));
        let (said, heard) = mpsc::channel();
        let stdout = child.stdout.take().unwrap();
        let drain = std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut first = String::new();
            reader.read_line(&mut first).unwrap();
            let _ = said.send(first);
            let mut rest = String::new();
            reader.read_to_string(&mut rest).unwrap();
            let _ = said.send(rest);
        });
        let line = heard
            .recv_timeout(Duration::from_secs(30))
            .expect("Node started");
        if line.is_empty() {
            let status = child.wait().unwrap();
            panic!(
                "Node did not start: {status}: {:?}",
                diagnostics.join().unwrap()
            );
        }
        let node: u32 = line.trim().parse().expect("guest process id");
        #[cfg(unix)]
        let node = Pid::from_raw(i32::try_from(node).unwrap());
        if mode != "exit" {
            #[cfg(unix)]
            {
                let launcher = Pid::from_raw(i32::try_from(child.id()).unwrap());
                assert_ne!(
                    getpgid(Some(node)).unwrap(),
                    launcher,
                    "separate Node group"
                );
                assert_eq!(
                    getpgid(Some(node)).unwrap(),
                    node,
                    "Node owns its terminal group"
                );
                let tools = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools");
                let mut sample = crate::hd_cmd(&tools, &dir.join("rss-cache"));
                sample
                    .args([
                        "run",
                        "check-process-tree-fixture",
                        "--engine=node",
                        "--jobs=2",
                        "--",
                    ])
                    .arg(launcher.to_string())
                    .arg(node.to_string());
                let sampled = finish(
                    spawn(sample, Stdio::null()),
                    Duration::from_secs(30),
                    "RSS fixture",
                );
                if !sampled.status.success() {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("RSS fixture: {sampled:?}");
                }
                assert_eq!(
                    sampled.stdout,
                    b"RSS includes launcher and separately grouped Node\n"
                );
                if mode == "stopped" {
                    killpg(node, Signal::SIGSTOP).unwrap();
                    std::thread::sleep(Duration::from_millis(50));
                }
                if mode == "group" {
                    killpg(launcher, Signal::SIGKILL).unwrap();
                } else {
                    kill(launcher, Signal::SIGKILL).unwrap();
                }
            }
            #[cfg(windows)]
            child.kill().unwrap();
        }
        let output = finish(child, Duration::from_secs(10), "Node's CLI parent");
        if mode == "exit" {
            assert!(output.status.success(), "{output:?}");
        }
        let ended = heard.recv_timeout(Duration::from_secs(5)).is_ok();
        #[cfg(unix)]
        if !ended {
            let _ = kill(node, Signal::SIGKILL);
        }
        assert!(
            ended,
            "Node {node} retained its output pipe after the launcher ended: {mode}"
        );
        drain.join().unwrap();
        assert!(diagnostics.join().unwrap().unwrap().is_empty());
        #[cfg(unix)]
        {
            let deadline = Instant::now() + Duration::from_secs(5);
            while kill(node, None).is_ok() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(kill(node, None).is_err(), "Node survived: {mode}");
        }
    }
}

#[test]
fn node_time_limit_cuts_a_socket_wait_after_flushing_output() {
    let dir = Scratch::new(env!("CARGO_TARGET_TMPDIR"), "node-accept-wait");
    let wasm = build(
        &dir,
        "accepts",
        include_str!(
            "programs/node_host_exit/node_time_limit_cuts_a_socket_wait_after_flushing_output.hd"
        ),
    );
    let started = Instant::now();
    let mut command = hd(&dir);
    command
        .arg(&wasm)
        .args(["--engine=node", "--cap", "Net=127.0.0.1", "--time-limit=1s"]);
    let output = finish(spawn(command, Stdio::null()), Duration::from_secs(20), "hd");
    assert_eq!(output.status.code(), Some(3), "{output:?}");
    assert_eq!(output.stdout, b"before\n");
    assert_eq!(output.stderr, TIME_PANIC);
    assert!(started.elapsed() >= Duration::from_secs(1));
}

#[test]
fn node_time_limit_ends_a_read_of_input_that_never_comes() {
    let dir = Scratch::new(env!("CARGO_TARGET_TMPDIR"), "node-input-wait");
    let wasm = build(
        &dir,
        "reads",
        include_str!(
            "programs/node_host_exit/node_time_limit_ends_a_read_of_input_that_never_comes.hd"
        ),
    );
    let mut command = hd(&dir);
    command
        .arg(&wasm)
        .args(["--engine=node", "--time-limit=1s"]);
    // The pipe stays open and empty: the process must still exit.
    let mut child = spawn(command, Stdio::piped());
    let input = child.stdin.take().unwrap();
    let output = finish(child, Duration::from_secs(20), "hd");
    drop(input);
    assert_eq!(output.status.code(), Some(3), "{output:?}");
    assert_eq!(output.stdout, b"prompt\n");
    assert_eq!(output.stderr, TIME_PANIC);
}

#[test]
fn node_time_limit_leaves_input_lines_to_the_program() {
    let dir = Scratch::new(env!("CARGO_TARGET_TMPDIR"), "node-input-lines");
    let wasm = build(
        &dir,
        "lines",
        include_str!(
            "programs/node_host_exit/node_time_limit_leaves_input_lines_to_the_program.hd"
        ),
    );
    let mut command = hd(&dir);
    command
        .arg(&wasm)
        .args(["--engine=node", "--time-limit=60s"]);
    let mut child = spawn(command, Stdio::piped());
    let mut input = child.stdin.take().unwrap();
    std::io::Write::write_all(&mut input, b"one\r\ntwo").unwrap();
    drop(input);
    let output = finish(child, Duration::from_secs(30), "hd");
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"[one]\n[two]\nend\n");
    assert_eq!(output.stderr, b"");
}

#[cfg(unix)]
#[test]
fn node_time_limit_ends_a_child_process_wait() {
    let dir = Scratch::new(env!("CARGO_TARGET_TMPDIR"), "node-process-wait");
    let wasm = build(
        &dir,
        "waits",
        include_str!("programs/node_host_exit/node_time_limit_ends_a_child_process_wait.hd"),
    );
    let started = Instant::now();
    let mut command = hd(&dir);
    command
        .arg(&wasm)
        .args(["--engine=node", "--cap", "Process=sleep", "--time-limit=1s"]);
    let output = finish(spawn(command, Stdio::null()), Duration::from_secs(20), "hd");
    assert_eq!(output.status.code(), Some(3), "{output:?}");
    assert_eq!(output.stdout, b"started\n");
    assert_eq!(output.stderr, TIME_PANIC);
    assert!(started.elapsed() < Duration::from_secs(20));
}

/// A package `probe` with `lib` as its `src/lib.hd`, and `tests` as the
/// integration test file `tests/waits.hd`, run by `hd test` on V8 under
/// `--time-limit=limit`.
fn test_run(name: &str, lib: &str, tests: &str, limit: &str) -> Output {
    let dir = Scratch::new(env!("CARGO_TARGET_TMPDIR"), name);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::create_dir_all(dir.join("tests")).unwrap();
    std::fs::write(dir.join("hd.toml"), "[package]\nname = \"probe\"\n\n[capabilities]\nConsole = true\nConsoleInput = true\nFsRead = true\nNet = true\nProcess = true\n\n[dev-capabilities]\nClock = true\n").unwrap();
    std::fs::write(dir.join("src/lib.hd"), lib).unwrap();
    std::fs::write(dir.join("tests/waits.hd"), tests).unwrap();
    let mut command = hd(&dir);
    command.args(["test", "--engine=node", limit]);
    finish(
        spawn(command, Stdio::null()),
        Duration::from_mins(1),
        "hd test",
    )
}

const SPIN: &str = include_str!("programs/node_host_exit/spin.hd");

/// The report is the one `--engine=wasmtime` prints for the same package.
#[test]
fn node_test_time_limit_fails_a_busy_case_and_row_like_wasmtime() {
    let started = Instant::now();
    let output = test_run("node-test-busy", SPIN, "", "--time-limit=300ms");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "PANIC src/lib.hd:10: spins\n    \
         panic: time-limit: the program exceeded its time limit\n    \
         repro: hd test src/lib.hd --filter \"spins\"\n\
         PANIC src/lib.hd:16: rows[1]\n    \
         panic: time-limit: the program exceeded its time limit\n    \
         repro: hd test src/lib.hd --filter \"rows[1]\"\n\
         test result: FAILED. 3 passed; 2 failed; 0 ignored\n",
        "{output:?}"
    );
    assert_eq!(output.stderr, b"", "{output:?}");
    assert_eq!(output.status.code(), Some(1));
    assert!(started.elapsed() < Duration::from_secs(30));
}

const WAITS: &str = include_str!("programs/node_host_exit/waits.hd");

#[test]
fn node_test_time_limit_cuts_host_waits_at_the_limit() {
    let started = Instant::now();
    let output = test_run(
        "node-test-waits",
        include_str!(
            "programs/node_host_exit/node_test_time_limit_cuts_host_waits_at_the_limit.hd"
        ),
        WAITS,
        "--time-limit=500ms",
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "PANIC tests/waits.hd:4: sleeps\n    \
         panic: time-limit: the program exceeded its time limit\n    \
         repro: hd test tests/waits.hd --filter \"sleeps\"\n\
         PANIC tests/waits.hd:8: accepts\n    \
         panic: time-limit: the program exceeded its time limit\n    \
         repro: hd test tests/waits.hd --filter \"accepts\"\n\
         test result: FAILED. 1 passed; 2 failed; 0 ignored\n",
        "{output:?}"
    );
    assert_eq!(output.status.code(), Some(1));
    // Two waits of 30 s and an accept that never ends, cut at 500 ms each.
    assert!(started.elapsed() < Duration::from_secs(30));
}

/// `cli.limit.test`: each case has the whole limit on its own.
#[test]
fn node_test_time_limit_applies_to_each_case_on_its_own() {
    let tests = include_str!(
        "programs/node_host_exit/node_test_time_limit_applies_to_each_case_on_its_own.hd"
    );
    let output = test_run(
        "node-test-each",
        include_str!(
            "programs/node_host_exit/node_test_time_limit_applies_to_each_case_on_its_own_2.hd"
        ),
        tests,
        "--time-limit=1s",
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "test result: ok. 3 passed; 0 failed; 0 ignored\n",
        "{output:?}"
    );
    assert_eq!(output.status.code(), Some(0));
}

/// Makes the FIFO `path`, which no process writes to.
#[cfg(unix)]
fn fifo(path: &Path) {
    let status = Command::new("mkfifo").arg(path).status().unwrap();
    assert!(status.success(), "mkfifo {}", path.display());
}

/// A read of a FIFO with no writer blocks a host worker thread in a system
/// call that the time limit cannot cut (#229): the run still ends.
#[cfg(unix)]
#[test]
fn node_time_limit_ends_a_run_blocked_in_a_file_read() {
    let dir = Scratch::new(env!("CARGO_TARGET_TMPDIR"), "node-fifo-read");
    let wasm = build(
        &dir,
        "fifo",
        include_str!(
            "programs/node_host_exit/node_time_limit_ends_a_run_blocked_in_a_file_read.hd"
        ),
    );
    std::fs::create_dir_all(dir.join("pipe")).unwrap();
    fifo(&dir.join("pipe/ff"));
    let mut command = hd(&dir);
    command
        .arg(&wasm)
        .args(["--engine=node", "--cap", "FsRead=pipe", "--time-limit=1s"]);
    let output = finish(spawn(command, Stdio::null()), Duration::from_secs(20), "hd");
    assert_eq!(output.status.code(), Some(3), "{output:?}");
    assert_eq!(output.stdout, b"before\n");
    assert_eq!(output.stderr, TIME_PANIC);
}

/// `hd test` ends too once a case blocked in a FIFO read is cut (#229).
#[cfg(unix)]
#[test]
fn node_test_time_limit_ends_a_run_blocked_in_a_file_read() {
    let dir = Scratch::new(env!("CARGO_TARGET_TMPDIR"), "node-test-fifo-read");
    let package = dir.join("probe");
    std::fs::create_dir_all(package.join("src")).unwrap();
    std::fs::create_dir_all(package.join("tests")).unwrap();
    std::fs::write(package.join("hd.toml"), "[package]\nname = \"probe\"\n\n[capabilities]\nConsole = true\nConsoleInput = true\nFsRead = true\nNet = true\nProcess = true\n\n[dev-capabilities]\nClock = true\n").unwrap();
    std::fs::write(
        package.join("src/lib.hd"),
        include_str!(
            "programs/node_host_exit/node_test_time_limit_ends_a_run_blocked_in_a_file_read.hd"
        ),
    )
    .unwrap();
    std::fs::write(
        package.join("tests/reads.hd"),
        include_str!(
            "programs/node_host_exit/node_test_time_limit_ends_a_run_blocked_in_a_file_read_2.hd"
        ),
    )
    .unwrap();
    // Outside the package, whose files `hd test` reads.
    fifo(&dir.join("ff"));
    let mut command = hd(&package);
    command.args([
        "test",
        "--engine=node",
        "--cap",
        "FsRead=../ff",
        "--time-limit=1s",
    ]);
    let output = finish(
        spawn(command, Stdio::null()),
        Duration::from_mins(1),
        "hd test",
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "PANIC tests/reads.hd:4: reads\n    \
         panic: time-limit: the program exceeded its time limit\n    \
         repro: hd test tests/reads.hd --filter \"reads\"\n\
         test result: FAILED. 1 passed; 1 failed; 0 ignored\n",
        "{output:?}"
    );
    assert_eq!(output.status.code(), Some(1));
}
