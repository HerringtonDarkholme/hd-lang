//! A real signal sent to `hd` is handled by the waiting program, which
//! finishes normally and runs cleanup instead of cancelling the entry.
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use std::io::{BufRead as _, BufReader, Read as _};
use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
use std::process::Stdio;
use std::sync::mpsc;
use std::time::{Duration, Instant};

fn handles(engine: &str, supervised: bool) {
    for (kind, signal, handled) in [
        ("Interrupt", Signal::SIGINT, true),
        ("Terminate", Signal::SIGTERM, true),
        ("Hangup", Signal::SIGHUP, true),
        ("Hangup", Signal::SIGINT, false),
        ("Interrupt", Signal::SIGHUP, false),
    ] {
        let dir = hd_testkit::Scratch::new(
            env!("CARGO_TARGET_TMPDIR"),
            &format!("signals-{engine}-{kind}-{supervised}"),
        );
        std::fs::write(
            dir.join("main.hd"),
            include_str!("programs/signals/program.hd"),
        )
        .unwrap();
        let mut command = hd_testkit::node::child(env!("CARGO_BIN_EXE_hd"));
        command
            .current_dir(&dir)
            .env("HD_CACHE", crate::shared_objects(dir.cache()))
            .env_remove("HD_ENGINE")
            .args(["--engine", engine, "main.hd"]);
        if supervised {
            command.args(["--time-limit", "30s"]);
        }
        let mut child = command
            .args(["--", kind])
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (sent, heard) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                if sent.send(line.unwrap()).is_err() {
                    break;
                }
            }
        });
        let result = || {
            assert_eq!(
                heard.recv_timeout(Duration::from_secs(30)).unwrap(),
                "ready"
            );
            // stdout is flushed before the host enters its wait. Allow that
            // transition before sending to the parent process alone.
            std::thread::sleep(Duration::from_millis(200));
            kill(Pid::from_raw(i32::try_from(child.id()).unwrap()), signal).unwrap();
            let deadline = Instant::now() + Duration::from_secs(10);
            let status = loop {
                if let Some(status) = child.try_wait().unwrap() {
                    break status;
                }
                assert!(
                    Instant::now() < deadline,
                    "signal did not complete {engine} {kind}"
                );
                std::thread::sleep(Duration::from_millis(10));
            };
            let mut stderr = String::new();
            child
                .stderr
                .take()
                .unwrap()
                .read_to_string(&mut stderr)
                .unwrap();
            let default = signal == Signal::SIGHUP && kind != "Hangup";
            let code = status
                .code()
                .or_else(|| status.signal().map(|signal| 128 + signal));
            assert_eq!(
                code,
                Some(if handled {
                    0
                } else if default {
                    129
                } else {
                    130
                }),
                "{engine} {kind}: {stderr}"
            );
            assert_eq!(
                stderr.trim_end(),
                if handled || default { "" } else { "cancelled" },
                "{engine} {kind}"
            );
            let expected = if handled {
                vec!["handled", "cleanup"]
            } else if default {
                vec![]
            } else {
                vec!["cleanup"]
            };
            assert_eq!(heard.into_iter().collect::<Vec<_>>(), expected);
        };
        // Keep failures from leaving a child or helper alive.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(result));
        let _ = child.kill();
        let _ = child.wait();
        if let Err(error) = result {
            std::panic::resume_unwind(error);
        }
    }
}
#[test]
fn node_handles_all_signal_kinds_and_runs_cleanup() {
    handles("node", false);
}
#[test]
fn node_supervised_handles_all_signal_kinds_and_runs_cleanup() {
    handles("node", true);
}
#[cfg(feature = "wasmtime")]
#[test]
fn wasmtime_handles_all_signal_kinds_and_runs_cleanup() {
    handles("wasmtime", false);
}

/// `hd test` binds a granted `Signals` on every engine (#2611). A real signal
/// that a test's `signal` task sends to its own host completes only the live
/// waits of its kind. Once a test's only wait is cancelled, the same signal
/// takes its default action and ends the test host.
fn test_waits(engine: &str) {
    let dir = hd_testkit::Scratch::new(
        env!("CARGO_TARGET_TMPDIR"),
        &format!("signals-test-{engine}"),
    );
    for (path, text) in [
        (
            "hd.toml",
            "[package]\nname = \"waits\"\n\n[capabilities]\nArgs = true\nProcess = true\n\n\
             [dev-capabilities]\nClock = true\nSignals = true\n",
        ),
        (
            "tasks/signal.hd",
            include_str!("programs/signals/signal_task.hd"),
        ),
        (
            "tests/live.hd",
            include_str!("programs/signals/live_waits.hd"),
        ),
        (
            "tests/released.hd",
            include_str!("programs/signals/released_wait.hd"),
        ),
    ] {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let run = |file: &str| {
        crate::hd_cmd(&dir, &dir.cache())
            .args(["test", file, "--engine", engine, "--format", "json"])
            .args(["--time-limit", "30s"])
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };
    let live = run("tests/live.hd");
    assert!(
        live.status.success(),
        "{engine}: {}{}",
        String::from_utf8_lossy(&live.stdout),
        String::from_utf8_lossy(&live.stderr)
    );
    let released = run("tests/released.hd");
    let stdout = String::from_utf8_lossy(&released.stdout);
    // Node's test host ends by the signal, and `hd` with it, as the
    // in-process engine's host, `hd` itself, ends (`cli.cancel.test`).
    assert_eq!(
        released.status.signal(),
        Some(Signal::SIGTERM as i32),
        "{engine}: {stdout}"
    );
}
#[test]
fn node_test_waits_complete_on_their_kind_and_release_on_cancel() {
    test_waits("node");
}
#[cfg(feature = "wasmtime")]
#[test]
fn wasmtime_test_waits_complete_on_their_kind_and_release_on_cancel() {
    test_waits("wasmtime");
}

/// `hd test` passes a SIGINT sent to `hd` alone on to the host that runs
/// the tests, on every engine (`cli.cancel.test`, #2742). A test's wait of
/// that kind completes and the test passes; with no wait of its kind, the
/// signal's default action ends `hd test`.
fn test_hears_hd(engine: &str) {
    for (file, waits) in [("hd_waits", true), ("hd_unhandled", false)] {
        let dir = hd_testkit::Scratch::new(
            env!("CARGO_TARGET_TMPDIR"),
            &format!("signals-test-hd-{engine}-{file}"),
        );
        let source = match file {
            "hd_waits" => include_str!("programs/signals/hd_waits.hd"),
            _ => include_str!("programs/signals/hd_unhandled.hd"),
        };
        for (path, text) in [
            (
                "hd.toml",
                "[package]\nname = \"waits\"\n\n[capabilities]\nProcess = true\n\n\
                 [dev-capabilities]\nSignals = true\n",
            ),
            (
                "tasks/ready.hd",
                include_str!("programs/signals/ready_task.hd"),
            ),
            ("tests/wait.hd", source),
        ] {
            let path = dir.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let mut child = crate::hd_cmd(&dir, &dir.cache())
            .args(["test", "--engine", engine, "--time-limit", "60s"])
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let result = || {
            let deadline = Instant::now() + Duration::from_mins(2);
            while !dir.join("ready").exists() {
                assert!(
                    child.try_wait().unwrap().is_none(),
                    "{engine} {file}: hd ended before the test was ready"
                );
                assert!(Instant::now() < deadline, "{engine} {file}: never ready");
                std::thread::sleep(Duration::from_millis(10));
            }
            let pid = Pid::from_raw(i32::try_from(child.id()).unwrap());
            kill(pid, Signal::SIGINT).unwrap();
            let deadline = Instant::now() + Duration::from_secs(30);
            let status = loop {
                if let Some(status) = child.try_wait().unwrap() {
                    break status;
                }
                assert!(
                    Instant::now() < deadline,
                    "{engine} {file}: hd test did not end after the signal"
                );
                std::thread::sleep(Duration::from_millis(10));
            };
            let mut stdout = String::new();
            child
                .stdout
                .take()
                .unwrap()
                .read_to_string(&mut stdout)
                .unwrap();
            if waits {
                assert!(status.success(), "{engine}: {stdout}");
                assert!(stdout.contains("1 passed"), "{engine}: {stdout}");
            } else {
                assert_eq!(
                    status.signal(),
                    Some(Signal::SIGINT as i32),
                    "{engine}: {stdout}"
                );
            }
        };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(result));
        let _ = child.kill();
        let _ = child.wait();
        if let Err(error) = result {
            std::panic::resume_unwind(error);
        }
    }
}
#[test]
fn node_test_hears_a_signal_sent_to_hd() {
    test_hears_hd("node");
}
#[cfg(feature = "wasmtime")]
#[test]
fn wasmtime_test_hears_a_signal_sent_to_hd() {
    test_hears_hd("wasmtime");
}
