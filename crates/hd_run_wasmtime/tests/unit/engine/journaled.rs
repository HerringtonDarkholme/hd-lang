//! Durable runs for the tests of the host: the engine that `hd` runs
//! (`hd_stages::durable`), on a run directory of its own, whose journal a
//! test cuts as a crash would and resumes. What the engine records and
//! decides has its tests beside it (`selfhost/src/durable`); these check
//! that a host does what it says.

use std::rc::Rc;
use std::sync::{OnceLock, PoisonError};
use std::time::Duration;

use hd_base::wire::{Reader, Writer};
use hd_run::durable::RunConfig;
use hd_run::durable::files::{self, Files, Machine};
use hd_run_wasmtime::Wrapped;
use hd_stages::durable::{Durable, Kind, Now, Row};
use hd_stages::{Program, StageRunner as _};
use hd_stages_wasmtime::Stages;

/// The run's directory, on a disk that a test cuts off: appends past `left`
/// fail, and with `torn` the failing one leaves half its row behind.
struct Disk {
    files: Files,
    left: usize,
    torn: bool,
    /// How long the journal is.
    len: usize,
}

impl Machine for Disk {
    fn serve(&mut self, request: &[u8]) -> Vec<u8> {
        /// The number and the file's before the bytes of an append.
        const HEAD: usize = 5;
        match request[0] {
            files::APPEND if self.left == 0 => {
                if std::mem::take(&mut self.torn) {
                    let half = HEAD + (request.len() - HEAD) / 2;
                    self.files.serve(&request[..half]);
                }
                files::answer(Err(std::io::Error::other("crashed")))
            }
            files::APPEND => {
                self.left -= 1;
                let answer = self.files.serve(request);
                self.len += request.len() - HEAD;
                // What a power-loss test sees of the storage order.
                hd_run_wasmtime::internals::fs::mark(self.len);
                answer
            }
            files::OPEN => {
                let answer = self.files.serve(request);
                let len = answer.get(HEAD..).and_then(|len| len.try_into().ok());
                self.len = usize::try_from(u64::from_le_bytes(len.unwrap_or_default())).unwrap();
                answer
            }
            _ => self.files.serve(request),
        }
    }

    fn program(&mut self) -> &mut Vec<u8> {
        self.files.program()
    }
}

/// An instance of the durable stage on `machine`, whose wall clock is `ahead`
/// of the system's.
fn stage(machine: impl Machine + 'static, ahead: Duration) -> Durable {
    static STAGES: OnceLock<Stages> = OnceLock::new();
    let stages = STAGES.get_or_init(|| {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/stages/native");
        let stage_dir = hd_stages::StageDir::dev().unwrap();
        let program = Program::Durable;
        let hash = stage_dir.hash(program).unwrap();
        let image = move || {
            let wasm = stage_dir.read(program)?;
            hd_run_wasmtime::kept_stage(dir.as_ref(), program.name(), &wasm)
        };
        Stages::new(vec![(program, hash, Box::new(image))], |why| {
            panic!("{why}")
        })
    });
    let start = std::time::Instant::now();
    let nanos = |d: Duration| u64::try_from(d.as_nanos()).unwrap();
    let clocks = move || Now {
        wall: nanos(std::time::UNIX_EPOCH.elapsed().unwrap() + ahead),
        monotonic: nanos(start.elapsed()),
    };
    let front = stages.tool(Program::Durable).unwrap();
    Durable::timed(front, Box::new(machine), Box::new(clocks))
}

/// A run's directory, `.hd/runs/ID` below `root`.
struct Dir {
    root: tempfile::TempDir,
    id: String,
}

/// The journal of a run: its bytes, as they were when it was taken.
#[derive(Clone)]
pub(crate) struct Journal {
    dir: Rc<Dir>,
    pub(crate) bytes: Vec<u8>,
}

/// A run's engine, and its directory.
pub(crate) struct Run {
    pub(crate) engine: Wrapped,
    dir: Rc<Dir>,
}

const ANY_PROGRAM: &[u8] = b"\0asm\x01\0\0\0";

impl Run {
    /// A fresh run whose journal takes `left` rows, the header one, and tears
    /// the one after them with `torn`.
    pub(crate) fn fresh(left: usize, torn: bool) -> Run {
        let root = tempfile::tempdir().unwrap();
        let config = RunConfig {
            providers: vec![],
            program: "durable".into(),
            profile: "default".into(),
            engine: "wasmtime".into(),
            grants: hd_run::Grants::default(),
            time_limit_ms: None,
            args: vec![],
            cwd: String::new(),
            package: None,
            entry: None,
        };
        let disk = Disk {
            files: Files::default(),
            left: left - 1,
            torn,
            len: 0,
        };
        let path = root.path().to_str().unwrap();
        let (id, engine) = stage(disk, Duration::ZERO)
            .start(path, ANY_PROGRAM.to_vec(), &config)
            .unwrap();
        let dir = Rc::new(Dir { root, id });
        Run { engine, dir }
    }

    /// Ends the run as its process would, which gives its lock back, and gives
    /// its journal.
    pub(crate) fn over(self) -> Journal {
        let journal = self.journal();
        drop(self.engine);
        journal
    }

    /// The journal as it is now.
    pub(crate) fn journal(&self) -> Journal {
        Journal {
            dir: Rc::clone(&self.dir),
            bytes: std::fs::read(self.dir.journal()).unwrap(),
        }
    }
}

impl Run {
    /// Counts the calls that wait or did, as far as the journal has them, as the
    /// run goes on.
    pub(crate) fn waits(&self) -> impl Fn() -> usize + Send + use<> {
        let (path, id) = (self.dir.journal(), self.dir.id.clone());
        move || {
            let bytes = std::fs::read(&path).unwrap();
            of(&rows(bytes, &id), Kind::Pending).count()
        }
    }
}

impl Dir {
    fn root(&self) -> &str {
        self.root.path().to_str().unwrap()
    }

    fn journal(&self) -> std::path::PathBuf {
        let run = self.root.path().join(".hd").join("runs").join(&self.id);
        run.join("journal")
    }
}

impl Journal {
    /// This journal's first `len` bytes.
    pub(crate) fn cut(&self, len: usize) -> Journal {
        Journal {
            dir: Rc::clone(&self.dir),
            bytes: self.bytes[..len].to_vec(),
        }
    }

    /// A resume of the run from this journal, `stopped` after the last row for
    /// that long. Only one goes on at a time.
    pub(crate) fn resume(&self, stopped: Duration) -> Run {
        std::fs::write(self.dir.journal(), &self.bytes).unwrap();
        let disk = Disk {
            files: Files::default(),
            left: usize::MAX,
            torn: false,
            len: 0,
        };
        let mut stage = stage(disk, stopped);
        stage.open(self.dir.root(), &self.dir.id).unwrap();
        Run {
            engine: stage.go_on(Ok(vec![])).unwrap(),
            dir: Rc::clone(&self.dir),
        }
    }

    /// Its whole rows.
    pub(crate) fn rows(&self) -> Vec<Row> {
        rows(self.bytes.clone(), &self.dir.id)
    }
}

/// A journal's bytes, for a stage that reads their rows.
struct Bytes(Vec<u8>);

impl Machine for Bytes {
    fn serve(&mut self, request: &[u8]) -> Vec<u8> {
        let mut r = Reader::new(&request[1..]);
        let mut out = Writer::default();
        match request[0] {
            files::EXISTS => out.u8(1),
            files::OPEN => {
                out.u32(0);
                out.u64(self.0.len() as u64);
            }
            files::READ_AT => {
                let (_, at, most) = (r.u32(), r.u64(), r.u64());
                let rest = &self.0[usize::try_from(at).unwrap()..];
                let most = usize::try_from(most).unwrap_or(usize::MAX);
                out.bytes.extend_from_slice(&rest[..rest.len().min(most)]);
            }
            files::CLOSE => {}
            op => panic!("a reader of rows asks for {op}"),
        }
        files::answer(Ok(out.bytes))
    }

    fn program(&mut self) -> &mut Vec<u8> {
        unreachable!("no run starts")
    }
}

/// The whole rows of `journal`, the run `id`'s.
fn rows(journal: Vec<u8>, id: &str) -> Vec<Row> {
    let mut stage = stage(Bytes(journal), Duration::ZERO);
    stage.rows("", id).unwrap()
}

/// The rows of kind `kind`.
pub(crate) fn of(rows: &[Row], kind: Kind) -> impl Iterator<Item = &Row> {
    rows.iter().filter(move |row| row.kind == Some(kind))
}

/// Whether the run of these rows ended.
pub(crate) fn ended(rows: &[Row]) -> bool {
    of(rows, Kind::End).next().is_some()
}

/// Whether `engine` replays.
pub(crate) fn replaying(engine: &Wrapped) -> bool {
    (engine.lock().unwrap_or_else(PoisonError::into_inner)).replaying()
}
