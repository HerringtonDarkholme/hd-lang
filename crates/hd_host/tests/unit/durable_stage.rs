//! The durable stage (`selfhost/src/bin/durable_stage.hd`) on this process's
//! files, which keeps the record of a guest in these tests. `hd` has it in its
//! own program (`selfhost/src/command/serving.hd`), over std's files.
//!
//! [`Files`] is the file system as the engine asks for it
//! (`selfhost/src/durable/machine.hd`, which says what each request holds): one
//! system call, or the few that make one step durable, for each request.

use std::fs::{File, OpenOptions};
use std::io::{self, Read as _, Seek as _, SeekFrom, Write as _};
use std::path::Path;

use hd_base::wire::{Reader, Writer};
use hd_cache::LockFile;
use hd_run::durable::{Probe, Stage};
use hd_run::journal::SharedStage;
use hd_stages::host_abi::answer as asked;
use hd_stages::{Front, Program, StageRunner as _};
use hd_stages_native::Stages;
use std::sync::{Arc, Mutex, OnceLock};

/// The first byte of a request.
pub(crate) const EXISTS: u8 = 1;
pub(crate) const MAKE_DIR: u8 = 2;
pub(crate) const WRITE: u8 = 3;
pub(crate) const WRITE_PROGRAM: u8 = 4;
pub(crate) const READ: u8 = 5;
pub(crate) const READ_PROGRAM: u8 = 6;
pub(crate) const LIST: u8 = 7;
pub(crate) const RENAME: u8 = 8;
pub(crate) const SYNC_DIR: u8 = 9;
pub(crate) const OPEN: u8 = 10;
pub(crate) const READ_AT: u8 = 11;
pub(crate) const APPEND: u8 = 12;
pub(crate) const CUT: u8 = 13;
pub(crate) const LOCK: u8 = 14;
pub(crate) const CLOSE: u8 = 15;
/// A call of the program's host ([`Probe`]), which is not a
/// machine's.
pub(crate) const PROBE: u8 = 16;

/// What a durable run needs of the machine it runs on.
pub(crate) trait Machine: Send {
    /// The answer to `request`: empty for a success with nothing to say, or 0
    /// and what it says, or 1 and the error's text.
    fn serve(&mut self, request: &[u8]) -> Vec<u8>;
}

enum Held {
    File(File),
    /// Held for its drop, which gives it back.
    Lock(#[expect(dead_code, reason = "unlocks when it drops")] LockFile),
}

/// The operating system's file system, and the run's program.
#[derive(Default)]
pub(crate) struct Files {
    program: Vec<u8>,
    /// By number; the place of a closed one is free. A run holds two.
    held: Vec<Option<Held>>,
}

/// An answer to an engine's request, from what a call gave.
pub(crate) fn answer(done: io::Result<Vec<u8>>) -> Vec<u8> {
    match done {
        Ok(said) if said.is_empty() => said,
        Ok(said) => [&[0], &said[..]].concat(),
        Err(why) => [&[1], why.to_string().as_bytes()].concat(),
    }
}

impl Machine for Files {
    fn serve(&mut self, request: &[u8]) -> Vec<u8> {
        answer(self.done(request))
    }
}

fn malformed() -> io::Error {
    io::Error::other("a durable run's request is malformed")
}

fn mode_0600(options: &mut OpenOptions) -> &mut OpenOptions {
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(options, 0o600);
    options
}

fn make_dir(path: &Path) -> io::Result<()> {
    let builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        let mut builder = builder;
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder
    };
    builder.create(path)
}

fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    let mut file = mode_0600(&mut options).open(path)?;
    file.write_all(bytes)?;
    file.sync_data()
}

/// The lock of the file `path`, which then holds this process's id; none
/// while another holds it.
fn lock(path: &Path) -> io::Result<Option<LockFile>> {
    let lock = LockFile::from(OpenOptions::new().write(true).open(path)?);
    match lock.try_lock() {
        Ok(()) => (),
        Err(std::fs::TryLockError::WouldBlock) => return Ok(None),
        Err(std::fs::TryLockError::Error(e)) => return Err(e),
    }
    lock.set_len(0)?;
    (&*lock).write_all(std::process::id().to_string().as_bytes())?;
    Ok(Some(lock))
}

impl Files {
    /// For a run that starts from `program`.
    pub(crate) fn of(program: &[u8]) -> Files {
        Files {
            program: program.to_vec(),
            held: Vec::new(),
        }
    }

    fn done(&mut self, request: &[u8]) -> io::Result<Vec<u8>> {
        let mut r = Reader::new(request);
        let mut out = Writer::default();
        let op = r.u8();
        if matches!(op, READ_AT | APPEND | CUT | CLOSE) {
            let number = r.u32() as usize;
            if op == CLOSE {
                if let Some(held) = self.held.get_mut(number) {
                    *held = None;
                }
                return Ok(out.bytes);
            }
            let Some(Some(Held::File(file))) = self.held.get_mut(number) else {
                return Err(malformed());
            };
            match op {
                READ_AT => {
                    let (at, most) = (r.u64(), r.u64());
                    file.seek(SeekFrom::Start(at))?;
                    file.take(most).read_to_end(&mut out.bytes)?;
                }
                // The lock keeps every other writer away, so the end stays
                // where it is found.
                APPEND => {
                    file.seek(SeekFrom::End(0))?;
                    file.write_all(r.rest())?;
                    file.sync_data()?;
                }
                _ => {
                    file.set_len(r.u64())?;
                    file.sync_data()?;
                }
            }
            return if r.ok() {
                Ok(out.bytes)
            } else {
                Err(malformed())
            };
        }
        let path = Path::new(r.str());
        if !r.ok() {
            return Err(malformed());
        }
        match op {
            EXISTS => out.u8(path.exists().into()),
            MAKE_DIR => make_dir(path)?,
            WRITE => write(path, r.rest())?,
            WRITE_PROGRAM => write(path, &self.program)?,
            READ => return std::fs::read(path),
            READ_PROGRAM => {
                self.program = std::fs::read(path)?;
                out.hash(hd_base::hash128(&self.program));
            }
            LIST => {
                let names = std::fs::read_dir(path)?
                    .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
                    .collect::<io::Result<Vec<_>>>()?;
                out.len_of(&names);
                for name in names {
                    out.str(&name);
                }
            }
            RENAME => std::fs::rename(path, r.str())?,
            // Windows has none.
            SYNC_DIR if cfg!(windows) => (),
            SYNC_DIR => File::open(path)?.sync_all()?,
            OPEN => {
                let file = OpenOptions::new().read(true).write(true).open(path)?;
                let len = file.metadata()?.len();
                out.u32(self.hold(Held::File(file)));
                out.u64(len);
            }
            LOCK => {
                if let Some(lock) = lock(path)? {
                    out.u32(self.hold(Held::Lock(lock)));
                }
            }
            _ => return Err(malformed()),
        }
        Ok(out.bytes)
    }

    /// The number of `held` from now on.
    ///
    /// cost: a look at each open file, two or three.
    fn hold(&mut self, held: Held) -> u32 {
        let free = self.held.iter().position(Option::is_none);
        let number = free.unwrap_or(self.held.len());
        if number == self.held.len() {
            self.held.push(None);
        }
        self.held[number] = Some(held);
        u32::try_from(number).unwrap_or(u32::MAX)
    }
}

struct DurableStage {
    front: Box<dyn Front>,
    machine: Option<Box<dyn Machine>>,
}

impl Stage for DurableStage {
    fn ask(&mut self, job: Vec<u8>, probe: &mut dyn Probe) -> io::Result<Vec<u8>> {
        let machine = &mut self.machine;
        let mut serve = |request: &[u8]| match (request.split_first(), &mut *machine) {
            (Some((&PROBE, call)), _) => {
                let mut r = Reader::new(call);
                answer(probe.probe(r.str(), r.str(), r.rest()))
            }
            (_, Some(machine)) => machine.serve(request),
            (_, None) => answer(Err(malformed())),
        };
        asked(&mut *self.front, job, &mut serve).map_err(io::Error::other)
    }
}

fn front() -> Box<dyn Front> {
    static STAGES: OnceLock<Stages> = OnceLock::new();
    let stages = STAGES.get_or_init(|| {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/stages/native");
        Stages::kept(dir.as_ref(), &[Program::Durable], |why| panic!("{why}"))
    });
    stages.tool(Program::Durable).expect("the durable stage")
}

/// An instance for a durable run on `machine`.
pub(crate) fn of_run(machine: impl Machine + 'static) -> Box<dyn Stage> {
    Box::new(DurableStage {
        front: front(),
        machine: Some(Box::new(machine)),
    })
}

/// An instance for the record of a REPL's session.
pub(crate) fn of_session() -> SharedStage {
    Arc::new(Mutex::new(DurableStage {
        front: front(),
        machine: None,
    }))
}
