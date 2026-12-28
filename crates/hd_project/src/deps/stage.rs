//! The packages stage (`selfhost/src/bin/packages_stage.hd`), which loads and
//! lists packages for the compiler's Rust tests: they have no program `hd` to
//! do it. This is its client: it gives a job, reads the disk for it, and reads
//! its answer.

use std::io::ErrorKind;
use std::path::Path;
use std::sync::{Mutex, OnceLock, PoisonError};

use hd_stages::Front;
use serde::{Deserialize, Serialize};

use crate::deps::wire::Loaded;

type Start = fn() -> Result<Box<dyn Front>, String>;

static INSTALLED: OnceLock<Start> = OnceLock::new();

/// Says how this process starts an instance of the stage. A later call changes
/// nothing.
pub fn install(start: Start) {
    INSTALLED.get_or_init(|| start);
}

/// This toolchain's version (`module.toolchain.*`).
const TOOLCHAIN: &str = env!("CARGO_PKG_VERSION");

fn failed(why: &str) -> String {
    format!("the package stage failed: {why}")
}

/// A path for the stage, whose paths are text.
fn utf8(path: &Path) -> Result<&str, String> {
    path.to_str()
        .ok_or_else(|| format!("{}: its path is not UTF-8", path.display()))
}

/// The packages to load, each with every package it reaches.
#[derive(Serialize)]
struct Job<'a> {
    directories: &'a [&'a str],
    toolchain: &'a str,
}

/// The stage's answer to `job`, on the instance that serves every job of this
/// process. Tests count the work of a build, not this
/// (`hd_base::work::uncounted`).
///
/// cost: the job's own work, and a copy of the job, of its answer and of each
/// file it reads.
fn run(job: &Job<'_>) -> Result<Loaded, String> {
    static SHARED: Mutex<Option<Box<dyn Front>>> = Mutex::new(None);
    let job = serde_json::to_vec(job).map_err(|e| e.to_string())?;
    let mut shared = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
    let given = hd_base::work::uncounted(|| {
        let start = INSTALLED.get().ok_or("no test says how to run it")?;
        let mut front = shared.take().map_or_else(start, Ok)?;
        // One that fails is gone; the next job starts another.
        let given = front.run(job, &mut serve)?;
        *shared = Some(front);
        Ok::<_, String>(given)
    });
    let [answer, ..] = given.map_err(|why| failed(&why))?;
    let answer = answer.ok_or_else(|| failed("it gave no answer"))?;
    serde_json::from_slice(&answer).map_err(|e| failed(&format!("its answer does not read: {e}")))
}

/// Loads the packages in `directories`, each with every package it reaches.
pub fn load(directories: &[&Path]) -> Result<Loaded, String> {
    let directories = directories.iter().map(|d| utf8(d));
    run(&Job {
        directories: &directories.collect::<Result<Vec<_>, _>>()?,
        toolchain: TOOLCHAIN,
    })
}

/// What the stage asks of the disk.
#[derive(Deserialize)]
enum Ask {
    Read { path: String },
    List { path: String },
    Kind { path: String },
    Canonicalize { path: String },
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

/// An answer starts with a byte: 1, or 0 for a path that is not there, or 2,
/// whose reason follows.
fn serve(request: &[u8]) -> Vec<u8> {
    let (kind, answer) = match answer(request) {
        Ok(answer) => (1, answer),
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            (0, Vec::new())
        }
        Err(e) => (2, e.to_string().into_bytes()),
    };
    [&[kind], &answer[..]].concat()
}

fn answer(request: &[u8]) -> std::io::Result<Vec<u8>> {
    let json = match serde_json::from_slice(request)? {
        Ask::Read { path } => return std::fs::read(path),
        Ask::List { path } => {
            let mut found = Vec::new();
            // cost: one listing, of the entries the stage asked for and reads.
            for entry in std::fs::read_dir(path)? {
                let entry = entry?;
                found.push((text(&entry.file_name())?, Kind::of(entry.file_type()?)));
            }
            serde_json::to_vec(&found)
        }
        Ask::Kind { path } => serde_json::to_vec(&Kind::of(std::fs::metadata(path)?.file_type())),
        Ask::Canonicalize { path } => {
            serde_json::to_vec(&text(hd_base::path::canonicalize(&path)?.as_os_str())?)
        }
    };
    Ok(json?)
}

fn text(path: &std::ffi::OsStr) -> std::io::Result<String> {
    let text = path.to_str().map(str::to_owned);
    text.ok_or_else(|| std::io::Error::other(format!("{}: not UTF-8", path.display())))
}
