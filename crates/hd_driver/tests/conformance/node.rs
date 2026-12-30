//! Runs a module on Node: one long-lived process per thread
//! (`host/conformance-worker.ts`), which gives each run a fresh host, and a
//! test program a fresh worker thread (`host/test-run.ts`).

use std::cell::RefCell;
use std::io::{Error, Read as _, Result, Write as _};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Stdio};

use serde::Deserialize;
use serde_json::json;

use super::run::{Ran, Work};

/// How many runs a process does before another replaces it, which is cheap
/// insurance against growth of V8's heap.
const USES: usize = 500;

struct Worker {
    child: Child,
    stdin: ChildStdin,
    stdout: ChildStdout,
    uses: usize,
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

thread_local! {
    static WORKER: RefCell<Option<Worker>> = const { RefCell::new(None) };
}

/// Starts this thread's process if it has none, so that it loads while the
/// first program builds.
pub fn warm() {
    // The run says why it did not start.
    let _ = WORKER.with_borrow_mut(|slot| worker(slot).map(|_| ()));
}

fn worker(slot: &mut Option<Worker>) -> Result<&mut Worker> {
    let kept = slot.take().filter(|w| w.uses < USES).and_then(|mut w| {
        w.child
            .try_wait()
            .is_ok_and(|ended| ended.is_none())
            .then_some(w)
    });
    let worker = match kept {
        Some(worker) => worker,
        None => start()?,
    };
    Ok(slot.insert(worker))
}

fn start() -> Result<Worker> {
    // V8's compile cache keeps the host's compiled code across starts, which
    // halves the time of one.
    let cache = Path::new(env!("CARGO_TARGET_TMPDIR")).join("node-compile-cache");
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../host/conformance-worker.ts");
    let mut child = hd_testkit::node::command()
        .env("NODE_COMPILE_CACHE", cache)
        // A property case's engine (`std.testing.engine`).
        .env("HD_TEST_ENGINE", hd_testkit::engine_file())
        .env("HD_TEST_EXECUTABLE", std::env::current_exe()?)
        .arg(script)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()?;
    let stdin = child.stdin.take().expect("a piped input");
    let stdout = child.stdout.take().expect("a piped output");
    Ok(Worker {
        child,
        stdin,
        stdout,
        uses: 0,
    })
}

/// Runs `work` of `wasm` under `profile`. A run that ends the process is tried
/// once more on a new one, and then fails as a program that crashes its own.
///
/// # Errors
/// Node does not start.
pub fn run(wasm: &[u8], profile: Option<&str>, work: &Work) -> std::result::Result<Ran, String> {
    WORKER.with_borrow_mut(|slot| {
        for _ in 0..2 {
            let worker =
                worker(slot).map_err(|why| format!("node entry worker failed to start: {why}"))?;
            if let Ok(ran) = worker.run(wasm, profile, work) {
                return Ok(ran);
            }
            *slot = None;
        }
        Ok(Ran {
            status: 1,
            stdout: Vec::new(),
            stderr: Vec::new(),
        })
    })
}

/// The header of an answer. The bytes that the program wrote follow it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Header {
    id: usize,
    status: i32,
    stdout_len: usize,
    stderr_len: usize,
}

impl Worker {
    fn run(&mut self, wasm: &[u8], profile: Option<&str>, work: &Work) -> Result<Ran> {
        let mut header = json!({
            "id": self.uses,
            "wasmLen": wasm.len(),
            "profile": profile,
            "scenario": null,
            "args": [],
            "stdinLen": 0,
        });
        match work {
            Work::Entry { scenario } => header["scenario"] = json!(scenario),
            Work::Tests { cases } => {
                let cases = cases.iter().filter_map(|case| {
                    let (test, init) = case.run?;
                    Some(format!("{test}:{init}:{}", case.kind))
                });
                header["tests"] = json!(cases.collect::<Vec<_>>().join(","));
            }
        }
        let header = header.to_string();
        let len = u32::try_from(header.len()).map_err(Error::other)?;
        self.stdin.write_all(&len.to_be_bytes())?;
        self.stdin.write_all(header.as_bytes())?;
        self.stdin.write_all(wasm)?;
        self.stdin.flush()?;

        let mut len = [0; 4];
        self.stdout.read_exact(&mut len)?;
        let len = usize::try_from(u32::from_be_bytes(len)).map_err(Error::other)?;
        let header: Header = serde_json::from_slice(&self.read(len)?)?;
        // The process answers in order, so another number means that the
        // stream lost its place.
        if header.id != self.uses {
            return Err(Error::other("node entry worker answered out of order"));
        }
        self.uses += 1;
        Ok(Ran {
            status: header.status,
            stdout: self.read(header.stdout_len)?,
            stderr: self.read(header.stderr_len)?,
        })
    }

    fn read(&mut self, len: usize) -> Result<Vec<u8>> {
        let mut bytes = vec![0; len];
        self.stdout.read_exact(&mut bytes)?;
        Ok(bytes)
    }
}
