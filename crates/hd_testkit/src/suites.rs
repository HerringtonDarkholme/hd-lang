//! The suites' program (`selfhost/src/suites`), which has the compiler and what the
//! test kit decides, for the tests in Rust that run what it makes.
//!
//! cost: one process for each test process that asks, started by the first job, and
//! a message each way for a job.

use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use hd_base::HashMap;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::builds::Wanted;

/// What a test asks (`Job` of `selfhost/src/suites/kit.hd`).
#[derive(Serialize)]
pub(crate) enum Job<'a> {
    Make {
        of: &'a Wanted<'a>,
        deltas: Vec<usize>,
    },
    StdArchive {
        files: &'a [(&'a str, &'a str)],
        bundle: bool,
    },
    Toolchains {
        list: &'a str,
        build: Option<&'a str>,
    },
}

/// What a job has before it, as `Header` of `selfhost/src/suites/jobs.hd`.
#[derive(Serialize)]
struct Header {
    id: u32,
    suite: &'static str,
    length: usize,
}

#[derive(Deserialize)]
struct Reply {
    id: u32,
    length: usize,
}

/// A process that does jobs, until it ends or its input does.
struct Crew {
    asks: Mutex<(ChildStdin, u32)>,
    /// Who waits for the answer of each job; none once the process ended.
    waiting: Mutex<Option<HashMap<u32, Sender<Vec<u8>>>>>,
}

fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The next `length` bytes of `from`.
fn bytes(from: &mut impl Read, length: usize) -> std::io::Result<Vec<u8>> {
    let mut bytes = vec![0; length];
    from.read_exact(&mut bytes)?;
    Ok(bytes)
}

/// The next answer: a header's length in four bytes, the header, and the answer.
fn answer(from: &mut impl Read) -> std::io::Result<(u32, Vec<u8>)> {
    let mut length = [0; 4];
    from.read_exact(&mut length)?;
    let header = bytes(from, u32::from_be_bytes(length) as usize)?;
    let Reply { id, length } = serde_json::from_slice(&header)?;
    Ok((id, bytes(from, length)?))
}

impl Crew {
    fn start(program: &Path) -> Result<Arc<Crew>, String> {
        let why = |e| format!("{} does not start: {e}", program.display());
        // No more than the tests of this process ask for at once.
        let threads = std::thread::available_parallelism().map_or(4, usize::from);
        // cost: one process for each test binary.
        let mut command = Command::new(program);
        command
            .args(["serve", &threads.to_string()])
            .current_dir(root())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        // cost: the same process.
        let mut child = hd_base::process::synchronized(|| command.spawn()).map_err(why)?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            unreachable!("ruled out: both are pipes")
        };
        let crew = Arc::new(Crew {
            asks: Mutex::new((stdin, 0)),
            waiting: Mutex::new(Some(HashMap::default())),
        });
        let listener = crew.clone();
        // cost: one thread, asleep but for a copy of each answer.
        std::thread::spawn(move || listener.listen(child, BufReader::new(stdout)));
        Ok(crew)
    }

    /// Gives each answer to the job that waits for it.
    fn listen(&self, mut child: Child, mut from: impl Read) {
        while let Ok((id, answer)) = answer(&mut from) {
            let waits = held(&self.waiting).as_mut().and_then(|all| all.remove(&id));
            if let Some(waits) = waits {
                let _ = waits.send(answer);
            }
        }
        // Each job that waits hears of it, since nothing holds its sender.
        held(&self.waiting).take();
        let _ = child.wait();
    }

    /// The answer to `job`; none if the process ended.
    fn ask(&self, job: &[u8]) -> Option<Vec<u8>> {
        let (sender, answer) = channel();
        {
            let mut asks = held(&self.asks);
            let (stdin, next) = &mut *asks;
            *next += 1;
            held(&self.waiting).as_mut()?.insert(*next, sender);
            let header = serde_json::to_vec(&Header {
                id: *next,
                suite: "Kit",
                length: job.len(),
            })
            .expect("a header is JSON");
            let length = u32::try_from(header.len()).expect("a short header");
            let message = [&length.to_be_bytes(), &header[..], job].concat();
            stdin.write_all(&message).ok()?;
        }
        answer.recv().ok()
    }
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The program: `HD_SUITES`, or what `scripts/hd-suites.sh` builds of this checkout.
fn program() -> Result<PathBuf, String> {
    if let Some(program) = std::env::var_os("HD_SUITES").filter(|at| !at.is_empty()) {
        return Ok(program.into());
    }
    // cost: a tenth of a second when the program is up to date.
    let mut command = Command::new("bash");
    command
        .args(["scripts/hd-suites.sh", "--program"])
        .current_dir(root())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // cost: the script once for each test binary.
    let out = hd_base::process::synchronized(|| command.spawn())
        .and_then(Child::wait_with_output)
        .map_err(|e| format!("scripts/hd-suites.sh: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).into_owned());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim_end().into())
}

/// The process of the tests of this one.
fn crew() -> Result<Arc<Crew>, String> {
    static PROGRAM: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    static CREW: Mutex<Option<Arc<Crew>>> = Mutex::new(None);
    let program = PROGRAM.get_or_init(program).as_ref()?;
    let mut crew = held(&CREW);
    if let Some(crew) = crew.as_ref().filter(|crew| held(&crew.waiting).is_some()) {
        return Ok(crew.clone());
    }
    Ok(crew.insert(Crew::start(program)?).clone())
}

/// The answer to `job`, which `bytes` follow, and the bytes that follow the answer.
///
/// # Errors
/// The program does not build or start, or it ends at the job.
pub(crate) fn ask<T: DeserializeOwned>(
    job: &Job<'_>,
    bytes: &[&[u8]],
) -> Result<(T, Vec<u8>), String> {
    let mut asked = serde_json::to_vec(job).map_err(|e| e.to_string())?;
    asked.push(b'\n');
    asked.extend(bytes.iter().copied().flatten());
    let mut answer = crew()?
        .ask(&asked)
        .ok_or("the suites' program ended at this job or one beside it")?;
    let end = (answer.iter().position(|byte| *byte == b'\n')).ok_or("an answer has a line")?;
    let rest = answer.split_off(end + 1);
    let line = serde_json::from_slice(&answer).map_err(|e| format!("the answer: {e}"))?;
    Ok((line, rest))
}
