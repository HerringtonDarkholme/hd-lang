//! A SIGINT or SIGTERM sent to the `hd` process alone, with no `Signals`
//! wait of its kind, ends `hd` by that signal at once (`cli.cancel.kill`,
//! #2881): the same whether its program waits on the host, computes, or
//! waits for a child process, which dies with it
//! (`cli.cancel.kill.children`). On the Node engine `hd` passes the
//! signal on to the program's process and then ends by it
//! (`cli.cancel.forward`). A `Signals` wait that handles it instead is
//! `signals.rs`'s.

use std::io::{BufRead as _, BufReader, Read as _};
use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use hd_testkit::Scratch;
use nix::sys::signal::{Signal, kill};
use nix::unistd::{Pid, getpgid, getpgrp};

/// Says `ready`, then waits on a timer for ten minutes.
const WAITING: &str = include_str!("programs/interrupt_signal/waiting.hd");

/// Says `ready`, waits once so the line is shown, then computes forever.
const COMPUTING: &str = include_str!("programs/interrupt_signal/computing.hd");

/// Says `ready`, then runs `sleep 100` and waits for it.
const CHILD: &str = include_str!("programs/interrupt_signal/child.hd");

/// How long after `hd` ends its child may take to be gone.
const CHILD_GONE: Duration = Duration::from_secs(1);

/// A running `hd`, in a process group of its own, whose program has
/// printed `ready`.
struct Run {
    child: Child,
    _dir: Scratch,
}

impl Run {
    fn start(engine: &str, name: &str, program: &str) -> Self {
        let dir = Scratch::new(env!("CARGO_TARGET_TMPDIR"), &format!("interrupt-{name}"));
        std::fs::write(dir.join("main.hd"), program).expect("write the program");
        let mut child = hd_testkit::node::child(env!("CARGO_BIN_EXE_hd"))
            .current_dir(&dir)
            .env("HD_CACHE", crate::shared_objects(dir.cache()))
            .env_remove("HD_ENGINE")
            .args(["--engine", engine, "--cap", "Process=sleep", "main.hd"])
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("run hd");
        let stdout = child.stdout.take().expect("standard output");
        let (said, heard) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if said.send(line).is_err() {
                    break;
                }
            }
        });
        let line = heard.recv_timeout(Duration::from_mins(2));
        assert_eq!(line, Ok("ready".to_owned()), "{name}: the program runs");
        // Past `ready`, into the wait, the computation or the child's start.
        std::thread::sleep(Duration::from_millis(300));
        Self { child, _dir: dir }
    }

    fn pid(&self) -> Pid {
        Pid::from_raw(i32::try_from(self.child.id()).expect("hd pid"))
    }

    /// Waits for `hd` to end: its status, standard error, and how long it
    /// took.
    fn finish(mut self) -> (std::process::ExitStatus, String, Duration) {
        let started = Instant::now();
        let deadline = started + Duration::from_mins(1);
        let status = loop {
            if let Some(status) = self.child.try_wait().expect("wait") {
                break status;
            }
            if Instant::now() > deadline {
                let _ = self.child.kill();
                let _ = self.child.wait();
                panic!("hd did not end after the signal");
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        let elapsed = started.elapsed();
        let mut stderr = String::new();
        self.child
            .stderr
            .take()
            .expect("standard error")
            .read_to_string(&mut stderr)
            .expect("read standard error");
        (status, stderr, elapsed)
    }
}

/// The processes `ps` lists: ID, parent ID, state and command name.
fn processes() -> Vec<(i32, i32, String, String)> {
    let out = Command::new("ps")
        .args(["-A", "-o", "pid=,ppid=,stat=,comm="])
        .output()
        .expect("run ps");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let id = words.next()?.parse().ok()?;
            let parent = words.next()?.parse().ok()?;
            let stat = words.next()?.to_owned();
            Some((id, parent, stat, words.collect::<Vec<_>>().join(" ")))
        })
        .collect()
}

/// The `sleep` process under `root`, waited for up to a minute.
fn sleep_under(root: Pid) -> Pid {
    let deadline = Instant::now() + Duration::from_mins(1);
    loop {
        let all = processes();
        let mut tree = vec![root.as_raw()];
        let mut at = 0;
        while let Some(&parent) = tree.get(at) {
            tree.extend(all.iter().filter(|p| p.1 == parent).map(|p| p.0));
            at += 1;
        }
        if let Some(found) = all
            .iter()
            .find(|p| tree.contains(&p.0) && p.3.rsplit('/').next() == Some("sleep"))
        {
            return Pid::from_raw(found.0);
        }
        assert!(
            Instant::now() < deadline,
            "the program's sleep did not start"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Whether `pid` has ended: no such process, or one that only waits to
/// be reaped.
fn gone(pid: Pid) -> bool {
    processes()
        .iter()
        .find(|p| p.0 == pid.as_raw())
        .is_none_or(|p| p.2.starts_with('Z'))
}

/// A sibling in the test binary's group, which a group kill that escaped
/// `hd`'s children would end.
struct GroupSibling(Child);

impl GroupSibling {
    fn start() -> Self {
        let child = Command::new("sleep")
            .arg("300")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("start process-group sibling");
        let sibling = Self(child);
        let pid = Pid::from_raw(i32::try_from(sibling.0.id()).expect("sibling pid"));
        assert_eq!(getpgid(Some(pid)).expect("sibling group"), getpgrp());
        sibling
    }

    fn assert_running(&mut self) {
        assert_eq!(
            self.0.try_wait().expect("poll sibling"),
            None,
            "the kill reached the test binary's process group"
        );
    }
}

impl Drop for GroupSibling {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// `signal` sent to `hd` alone ends it by that signal, with nothing on
/// standard error, for a program that waits, one that computes, and one
/// that waits for a child, alike; the child is gone within
/// [`CHILD_GONE`] of `hd`'s end.
fn ends_by(engine: &str, signal: Signal) {
    let mut sibling = GroupSibling::start();
    for (what, program) in [
        ("waiting", WAITING),
        ("computing", COMPUTING),
        ("child", CHILD),
    ] {
        let name = format!("{engine}-{what}-{signal}");
        let run = Run::start(engine, &name, program);
        assert_ne!(
            getpgid(Some(run.pid())).expect("hd group"),
            getpgrp(),
            "hd must not share the test binary's group"
        );
        let sleep = (what == "child").then(|| sleep_under(run.pid()));
        kill(run.pid(), signal).expect("signal hd");
        let (status, stderr, elapsed) = run.finish();
        assert_eq!(
            (status.code(), status.signal()),
            (None, Some(signal as i32)),
            "{name}: {stderr}"
        );
        assert_eq!(stderr, "", "{name}");
        assert!(elapsed < Duration::from_secs(10), "{name}: {elapsed:?}");
        if let Some(sleep) = sleep {
            let ended = Instant::now();
            while !gone(sleep) {
                assert!(
                    ended.elapsed() < CHILD_GONE,
                    "{name}: the child outlived hd"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        sibling.assert_running();
    }
}

#[test]
fn node_sigint_to_hd_ends_it_and_its_child_alike() {
    ends_by("node", Signal::SIGINT);
}

#[test]
fn node_sigterm_to_hd_ends_it_and_its_child_alike() {
    ends_by("node", Signal::SIGTERM);
}

#[cfg(feature = "wasmtime")]
#[test]
fn wasmtime_sigint_to_hd_ends_it_and_its_child_alike() {
    ends_by("wasmtime", Signal::SIGINT);
}

#[cfg(feature = "wasmtime")]
#[test]
fn wasmtime_sigterm_to_hd_ends_it_and_its_child_alike() {
    ends_by("wasmtime", Signal::SIGTERM);
}
