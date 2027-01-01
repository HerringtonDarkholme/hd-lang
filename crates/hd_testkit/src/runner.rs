//! What a test process does for a suite whose runner is hd
//! (`hd_stages::testing::Runner`): it starts the runner's jobs beside each
//! other, and answers what each asks of the files and of the compiler.
//!
//! cost: a job is an instance of the runner, about 1 ms, on one Node process
//! per thread, and one request per file.

use std::io::ErrorKind;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use hd_stages::testing::Runner;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// What was asked for, or nothing of that name, or why it failed.
pub type Answer = Result<Option<Vec<u8>>, String>;

/// What every runner asks: a line of JSON, which the text of a write follows.
/// A path is below the suite's folder.
#[derive(Deserialize)]
enum Ask {
    Read { path: String },
    List { path: String },
    Write { path: String },
    Remove { path: String },
}

/// The answer of `runner` to `job`, both JSON, with `ask` for what it asks.
///
/// # Errors
/// The runner failed, or gives something else.
pub fn job<T: DeserializeOwned>(
    runner: &Runner,
    job: &impl Serialize,
    ask: &mut dyn FnMut(&[u8]) -> Vec<u8>,
) -> Result<T, String> {
    let job = serde_json::to_vec(job).map_err(|e| e.to_string())?;
    let answer = runner.run(job, ask)?;
    serde_json::from_slice(&answer).map_err(|e| e.to_string())
}

/// The answer to `request`, after a byte that says which kind it is: from the
/// files below `root`, or from `more` for what only one suite asks, which also
/// gets the bytes after the line.
pub fn serve<A: DeserializeOwned>(
    root: &Path,
    request: &[u8],
    more: &mut dyn FnMut(A, &[u8]) -> Answer,
) -> Vec<u8> {
    let (kind, bytes) = match answer(root, request, more) {
        Ok(Some(given)) => (1, given),
        Ok(None) => (0, Vec::new()),
        Err(why) => (2, why.into_bytes()),
    };
    let mut out = Vec::with_capacity(bytes.len() + 1);
    out.push(kind);
    out.extend(bytes);
    out
}

fn answer<A: DeserializeOwned>(
    root: &Path,
    request: &[u8],
    more: &mut dyn FnMut(A, &[u8]) -> Answer,
) -> Answer {
    // JSON writes a newline in a text as an escape.
    let end = request.iter().position(|b| *b == b'\n');
    let (asked, text) = request.split_at(end.ok_or("a request ends its line")?);
    let Ok(ask) = serde_json::from_slice(asked) else {
        return more(
            serde_json::from_slice(asked).map_err(|e| e.to_string())?,
            &text[1..],
        );
    };
    match ask {
        Ask::Read { path } => found(std::fs::read(root.join(path))),
        Ask::List { path } => {
            // cost: one read of a folder per folder that a job asks for, in test runs.
            let entries = found(std::fs::read_dir(root.join(path)))?;
            let names = entries.map(|entries| {
                entries
                    .map(|entry| {
                        let entry = entry.map_err(|e| e.to_string())?;
                        // A link to a folder is one.
                        let folder = entry.path().is_dir();
                        Ok((entry.file_name().to_string_lossy().into_owned(), folder))
                    })
                    .collect::<Result<Vec<_>, String>>()
            });
            let names = names.transpose()?;
            Ok(names.map(|names| serde_json::to_vec(&names).expect("names are JSON")))
        }
        Ask::Write { path } => {
            let path = root.join(path);
            let folder = path.parent().expect("a file below the suite's folder");
            std::fs::create_dir_all(folder)
                .and_then(|()| std::fs::write(&path, &text[1..]))
                .map_err(|e| e.to_string())?;
            Ok(Some(Vec::new()))
        }
        Ask::Remove { path } => {
            Ok(found(std::fs::remove_file(root.join(path)))?.map(|()| Vec::new()))
        }
    }
}

fn found<T>(done: std::io::Result<T>) -> Result<Option<T>, String> {
    match done {
        Ok(given) => Ok(Some(given)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// What `run` gives, or the message of its panic.
///
/// # Errors
/// It panicked.
pub fn caught<T>(run: impl FnOnce() -> T) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(run)).map_err(|panic| {
        (panic.downcast_ref::<String>().cloned())
            .or_else(|| panic.downcast_ref::<&str>().map(|why| (*why).to_owned()))
            .unwrap_or_else(|| "a panic".to_owned())
    })
}

/// How many jobs run beside each other: `HD_TEST_JOBS`, else one per core up
/// to `most`. The machine is shared, and `RUST_TEST_THREADS` limits only
/// libtest's own threads.
#[must_use]
pub fn threads(most: usize) -> usize {
    std::env::var("HD_TEST_JOBS")
        .ok()
        .and_then(|jobs| jobs.trim().parse().ok())
        .filter(|&jobs: &usize| jobs >= 1)
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(4, |n| n.get().min(most)))
}

/// `run(i)` for each `i` of `order`, which holds each number below its length
/// once, on `threads` threads that take them in that order and have a stack of
/// `stack` bytes. The results are by number.
///
/// # Panics
/// `run` panics, or a thread does not start.
pub fn beside<R: Send>(
    threads: usize,
    stack: Option<usize>,
    order: &[usize],
    run: impl Fn(usize) -> R + Sync,
) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let done: Vec<Mutex<Option<R>>> = order.iter().map(|_| Mutex::new(None)).collect();
    std::thread::scope(|scope| {
        for _ in 0..threads.min(order.len()) {
            let mut builder = std::thread::Builder::new();
            if let Some(stack) = stack {
                builder = builder.stack_size(stack);
            }
            let work = || {
                while let Some(&at) = order.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let result = run(at);
                    *done[at].lock().unwrap_or_else(PoisonError::into_inner) = Some(result);
                }
            };
            builder.spawn_scoped(scope, work).expect("start a thread");
        }
    });
    done.into_iter()
        .map(|slot| {
            let slot = slot.into_inner().unwrap_or_else(PoisonError::into_inner);
            slot.expect("`order` holds each number")
        })
        .collect()
}
