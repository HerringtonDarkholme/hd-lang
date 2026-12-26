//! What the package stage asks of the machine, the requests of
//! `selfhost/src/bin/packages_stage.hd`: files, git, and file locks. It
//! decides nothing; every rule about a package is in the stage.
//!
//! A request is one line of JSON, and for `Write` and `Run` the bytes that
//! follow it. An answer starts with a byte: [`DONE`], [`MISSING`] for a
//! path that is not there, or [`FAILED`], whose reason follows.
//!
//! cost: per request, the system's work and one copy of its bytes.

use std::io::ErrorKind;
use std::path::Path;
use std::process::{Command, ExitStatus};
use std::time::Duration;

use hd_base::HashMap;
use serde::{Deserialize, Serialize};

use crate::cache::{Scratch, remove_tree, set_read_only};
use crate::process::{Failed, run_bounded};

pub(crate) const DONE: u8 = 1;
const MISSING: u8 = 0;
const FAILED: u8 = 2;

#[derive(Deserialize)]
enum Ask {
    Read {
        path: String,
    },
    List {
        path: String,
    },
    Kind {
        path: String,
    },
    Canonicalize {
        path: String,
    },
    Run {
        program: String,
        args: Vec<String>,
        env: Vec<(String, Option<String>)>,
        directory: Option<String>,
        seconds: u64,
    },
    Variable {
        name: String,
    },
    Fetching {
        key: String,
    },
    Download {
        url: String,
        path: String,
    },
    Scratch {
        parent: String,
    },
    MakeDirectories {
        path: String,
    },
    Write {
        path: String,
    },
    Rename {
        from: String,
        to: String,
    },
    MakeReadOnly {
        path: String,
    },
    RemoveTree {
        path: String,
    },
    Lock {
        path: String,
    },
    Unlock {
        path: String,
    },
}

#[derive(Serialize)]
enum Kind {
    File,
    Directory,
    Symlink,
    Other,
}

impl Kind {
    fn of(kind: std::fs::FileType) -> Kind {
        if kind.is_file() {
            Kind::File
        } else if kind.is_dir() {
            Kind::Directory
        } else if kind.is_symlink() {
            Kind::Symlink
        } else {
            Kind::Other
        }
    }
}

/// How a program ended; the bytes of its two outputs follow.
#[derive(Serialize)]
enum Ended {
    Exited {
        status: i32,
        signal: Option<i32>,
        stdout: usize,
    },
    NotFound,
    TimedOut,
    Failed {
        message: String,
    },
}

/// Why the machine could not do what it was asked.
enum Fault {
    Missing,
    Because(String),
}

impl Fault {
    fn of(path: &str, error: &std::io::Error) -> Fault {
        match error.kind() {
            ErrorKind::NotFound | ErrorKind::NotADirectory => Fault::Missing,
            _ => Fault::Because(format!("{path}: {error}")),
        }
    }
}

/// The machine, as one instance of the stage sees it. Dropping it removes
/// the scratch directories the instance left, and releases its locks.
#[derive(Default)]
pub(crate) struct Machine {
    /// By path.
    scratches: HashMap<String, Scratch>,
    locks: HashMap<String, hd_cache::LockFile>,
}

/// An answer, and whether its request only read the machine.
pub(crate) struct Served {
    pub(crate) answer: Vec<u8>,
    pub(crate) reads: bool,
}

impl Ask {
    /// Whether it only reads the machine.
    fn reads(&self) -> bool {
        matches!(
            self,
            Ask::Read { .. }
                | Ask::List { .. }
                | Ask::Kind { .. }
                | Ask::Canonicalize { .. }
                | Ask::Variable { .. }
        )
    }
}

/// A request's words, and the bytes after them.
fn parts(request: &[u8]) -> (serde_json::Result<Ask>, &[u8]) {
    // JSON text holds no newline of its own.
    let end = request.iter().position(|b| *b == b'\n');
    let (line, payload) = end.map_or((request, &[][..]), |at| {
        (&request[..at], &request[at + 1..])
    });
    (serde_json::from_slice(line), payload)
}

impl Machine {
    pub(crate) fn serve(&mut self, request: &[u8]) -> Served {
        let (ask, payload) = parts(request);
        match ask {
            Ok(ask) => Served {
                reads: ask.reads(),
                answer: self.answer(ask, payload),
            },
            Err(e) => {
                let why = format!("the machine does not know this request: {e}");
                Served {
                    answer: [&[FAILED], why.as_bytes()].concat(),
                    reads: false,
                }
            }
        }
    }

    /// The answer to a `request` that only reads; any other is not served.
    pub(crate) fn read(&mut self, request: &[u8]) -> Option<Vec<u8>> {
        let (ask, payload) = parts(request);
        let ask = ask.ok().filter(Ask::reads)?;
        Some(self.answer(ask, payload))
    }

    fn answer(&mut self, ask: Ask, payload: &[u8]) -> Vec<u8> {
        match self.done(ask, payload) {
            Ok(mut answer) => {
                answer.insert(0, DONE);
                answer
            }
            Err(Fault::Missing) => vec![MISSING],
            Err(Fault::Because(why)) => [&[FAILED], why.as_bytes()].concat(),
        }
    }

    fn done(&mut self, ask: Ask, payload: &[u8]) -> Result<Vec<u8>, Fault> {
        let nothing = |done: std::io::Result<()>, path: &str| {
            done.map(|()| Vec::new())
                .map_err(|e| Fault::Because(format!("{path}: {e}")))
        };
        match ask {
            Ask::Read { path } => std::fs::read(&path).map_err(|e| Fault::of(&path, &e)),
            Ask::List { path } => list(&path),
            Ask::Kind { path } => {
                let found = std::fs::metadata(&path).map_err(|e| Fault::of(&path, &e))?;
                Ok(json(&Kind::of(found.file_type())))
            }
            Ask::Canonicalize { path } => {
                let found = hd_base::path::canonicalize(&path).map_err(|e| Fault::of(&path, &e))?;
                Ok(json(&utf8(&found)?))
            }
            Ask::Run {
                program,
                args,
                env,
                directory,
                seconds,
            } => {
                // cost: one process per git command of a job, which only a job
                // that fetches, resolves a query or reads a tag has.
                let mut command = Command::new(program);
                command.args(args);
                for (name, value) in env {
                    match value {
                        Some(value) => command.env(name, value),
                        None => command.env_remove(name),
                    };
                }
                if let Some(directory) = directory {
                    command.current_dir(directory);
                }
                Ok(run(command, seconds, payload))
            }
            Ask::Variable { name } => std::env::var(name)
                .map(String::into_bytes)
                .map_err(|_| Fault::Missing),
            Ask::Fetching { key } => {
                eprintln!("hd: fetching {key}");
                Ok(Vec::new())
            }
            Ask::Download { url, path } => {
                download(&url, Path::new(&path)).map_err(Fault::Because)?;
                Ok(Vec::new())
            }
            Ask::Scratch { parent } => {
                let made = Scratch::new(Path::new(&parent)).map_err(Fault::Because)?;
                let path = utf8(&made.path)?.to_owned();
                let answer = json(&path);
                self.scratches.insert(path, made);
                Ok(answer)
            }
            Ask::MakeDirectories { path } => nothing(std::fs::create_dir_all(&path), &path),
            Ask::Write { path } => nothing(std::fs::write(&path, payload), &path),
            Ask::Rename { from, to } => nothing(std::fs::rename(&from, &to), &to),
            Ask::MakeReadOnly { path } => nothing(set_read_only(Path::new(&path), true), &path),
            Ask::RemoveTree { path } => {
                nothing(remove_tree(Path::new(&path)), &path)?;
                self.scratches.remove(&path);
                Ok(Vec::new())
            }
            Ask::Lock { path } => {
                let locked = lock(&path).map_err(|e| Fault::Because(format!("{path}: {e}")))?;
                self.locks.insert(path, locked);
                Ok(Vec::new())
            }
            Ask::Unlock { path } => {
                self.locks.remove(&path);
                Ok(Vec::new())
            }
        }
    }
}

/// cost: one streaming pass over the bytes that `url` serves.
fn download(url: &str, path: &Path) -> Result<(), String> {
    let transport =
        crate::stage::downloads()?.ok_or("this `hd` has no transport for release assets")?;
    let mut file = std::fs::File::create_new(path).map_err(|e| e.to_string())?;
    transport(url, &mut file)?;
    // Before the caller publishes it under the name of its bytes.
    file.sync_all().map_err(|e| e.to_string())
}

fn json<T: Serialize>(value: &T) -> Vec<u8> {
    serde_json::to_vec(value).expect("ruled out: strings and numbers are JSON")
}

/// The stage's paths are text (`std.path`).
fn utf8(path: &Path) -> Result<&str, Fault> {
    path.to_str()
        .ok_or_else(|| Fault::Because(format!("{}: its path is not UTF-8", path.display())))
}

fn list(path: &str) -> Result<Vec<u8>, Fault> {
    let mut found = Vec::new();
    // cost: one listing, of the entries the stage asked for and reads.
    for entry in std::fs::read_dir(path).map_err(|e| Fault::of(path, &e))? {
        let entry = entry.map_err(|e| Fault::of(path, &e))?;
        let kind = entry.file_type().map_err(|e| Fault::of(path, &e))?;
        let name = utf8(Path::new(&entry.file_name()))?.to_owned();
        found.push((name, Kind::of(kind)));
    }
    Ok(json(&found))
}

fn run(command: Command, seconds: u64, input: &[u8]) -> Vec<u8> {
    let (ended, output) = match run_bounded(command, Duration::from_secs(seconds), input.to_vec()) {
        Ok(output) => {
            let ended = Ended::Exited {
                // One that a signal ended has none.
                status: output.status.code().unwrap_or(-1),
                signal: signal(output.status),
                stdout: output.stdout.len(),
            };
            (ended, [output.stdout, output.stderr].concat())
        }
        Err(Failed::NotFound) => (Ended::NotFound, Vec::new()),
        Err(Failed::TimedOut) => (Ended::TimedOut, Vec::new()),
        Err(Failed::Other(message)) => (Ended::Failed { message }, Vec::new()),
    };
    [json(&ended), vec![b'\n'], output].concat()
}

#[cfg(unix)]
fn signal(status: ExitStatus) -> Option<i32> {
    std::os::unix::process::ExitStatusExt::signal(&status)
}

#[cfg(not(unix))]
fn signal(_: ExitStatus) -> Option<i32> {
    None
}

/// Waits for the exclusive lock of the file at `path`, which the system
/// releases when its process dies.
fn lock(path: &str) -> std::io::Result<hd_cache::LockFile> {
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?;
    let file = hd_cache::LockFile::from(file);
    file.lock()?;
    Ok(file)
}
