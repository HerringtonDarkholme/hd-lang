//! The package stage (`selfhost/src/bin/packages_stage.hd`), which holds
//! every rule about `hd.toml`, `hd.sum`, versions and the version cache.
//! This is its client: it gives a job, serves the machine to it
//! ([`crate::machine`]), and reads its answer.
//!
//! A job that only read files has the same answer while they hold the same
//! bytes. Its answer is kept in the compiled cache with the reads it made
//! and a hash of what each gave; the next command makes those reads itself
//! and compares, so a command in a package that did not change starts no
//! stage.
//!
//! Prior art: a constructive trace (Mokhov, Mitchell and Peyton Jones,
//! "Build Systems à la Carte", 2018, §4.2.2), as Shake and Bazel keep one
//! per rule; `hd_cache::reads_key` is the driver's.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};

use hd_base::wire::{Reader, Writer};
use hd_base::{Hash128, HashMap, StableHasher, hash128};
use hd_cache::{CacheStore, EntryKind};
use hd_stages::{Front, Given};
use serde::de::DeserializeOwned;

use crate::machine::Machine;
use crate::wire::{
    Change, Edits, FileIn, Installed, Job, Loaded, ManifestError, Mode, Read, Refusal, Refused,
    Selection, Settings, Sources, Sum, SumError, Targets, Template, Wanted,
};

/// How this process runs the stage.
pub struct Setup {
    /// Starts an instance.
    pub start: fn() -> Result<Box<dyn Front>, String>,
    /// The key of the stage: another stage's kept answers are not used.
    pub key: Hash128,
    /// This toolchain's version (`module.toolchain.*`).
    pub toolchain: &'static str,
    /// The target triple of this machine (`cli.host.c.file`).
    pub target: &'static str,
    /// Writes what an HTTPS address serves; `None` in an `hd` that loads no
    /// C library, and so fetches none.
    pub download: Option<Download>,
    /// Opens the store that keeps answers, when they are kept. A job opens
    /// it and drops it, since a store that stays open counts as another run
    /// to the build's own (`crates/hd_cache/DESIGN.md` §5.4).
    pub kept: Option<fn() -> Box<dyn CacheStore>>,
}

/// See [`Setup::download`].
pub type Download = fn(&str, &mut dyn std::io::Write) -> Result<(), String>;

/// Hears of a request, its answer and whether it only read.
type Seen<'a> = dyn FnMut(&[u8], &[u8], bool) + 'a;

static INSTALLED: OnceLock<fn() -> Setup> = OnceLock::new();

/// Says how this process runs the stage: `setup` is called by the first job.
/// A later call changes nothing.
pub fn install(setup: fn() -> Setup) {
    INSTALLED.get_or_init(|| setup);
}

fn setup() -> Result<&'static Setup, String> {
    static SETUP: OnceLock<Setup> = OnceLock::new();
    let installed = INSTALLED
        .get()
        .ok_or_else(|| failed("this program does not say how to run it (`hd_deps::install`)"))?;
    Ok(SETUP.get_or_init(installed))
}

/// See [`Setup::download`].
pub(crate) fn downloads() -> Result<Option<Download>, String> {
    Ok(setup()?.download)
}

/// The packages the user's commands reach: one instance of the stage,
/// which the first job that needs it starts, over the version cache in one
/// directory. The versions it listed and fetched serve its later jobs.
/// Dropping it ends the instance, and removes what a job left behind.
pub struct Remote {
    /// The cache directory (`cli.cache.directory`).
    cache: PathBuf,
    front: Option<Box<dyn Front>>,
    machine: Machine,
}

impl Drop for Remote {
    /// Ends the instance before the machine it asks. Uncounted, as its jobs
    /// are ([`Remote::run`]).
    fn drop(&mut self) {
        let front = self.front.take();
        hd_base::work::uncounted(|| drop(front));
    }
}

fn failed(why: &str) -> String {
    format!("the package stage failed: {why}")
}

/// A path for the stage, whose paths are text.
pub(crate) fn utf8(path: &Path) -> Result<&str, String> {
    path.to_str()
        .ok_or_else(|| format!("{}: its path is not UTF-8", path.display()))
}

impl Remote {
    /// Starts nothing.
    #[must_use]
    pub fn new(cache: PathBuf) -> Remote {
        Remote {
            cache,
            front: None,
            machine: Machine::default(),
        }
    }

    /// The stage's answer to `job`. Whether a command starts the stage
    /// depends on the cache, not on the program, so this is no counted work,
    /// as the store's own is not (`hd_base::work::uncounted`).
    ///
    /// cost: the job's own work, and a copy of the job, of its answer and
    /// of each file it reads.
    fn run<T: DeserializeOwned>(&mut self, job: &Job<'_>) -> Result<T, String> {
        hd_base::work::uncounted(|| {
            let job = serde_json::to_vec(job).map_err(|e| e.to_string())?;
            read(&self.answer(job, &mut |_, _, _| ())?)
        })
    }

    /// The same, for a job that only reads when all is well: from the
    /// answer kept of it when the files it read are as they were.
    ///
    /// cost: opening the store, then as `run`'s, or the reads of the kept
    /// answer and a hash of each.
    fn kept<T: DeserializeOwned>(&mut self, job: &Job<'_>) -> Result<T, String> {
        hd_base::work::uncounted(|| self.looked_up(job))
    }

    fn looked_up<T: DeserializeOwned>(&mut self, job: &Job<'_>) -> Result<T, String> {
        let job = serde_json::to_vec(job).map_err(|e| e.to_string())?;
        let setup = setup()?;
        let Some(open) = setup.kept else {
            return read(&self.answer(job, &mut |_, _, _| ())?);
        };
        let mut key = StableHasher::new("package-job-v1");
        key.hash(setup.key);
        key.bytes(&self.settings(setup)?);
        key.bytes(&job);
        let key = key.finish();
        let store = open();
        // Of the runs that miss it together, one starts the stage.
        if let Some(entry) = store.get_claimed(EntryKind::Depfiles, &key)
            && let Some(answer) = self.unchanged(&entry)
            && let Ok(answer) = read(answer)
        {
            store.touch(EntryKind::Depfiles, &key);
            return Ok(answer);
        }
        // `None` once the job did more than read.
        let mut reads: Option<Vec<(Vec<u8>, Hash128)>> = Some(Vec::new());
        let answer = self.answer(job, &mut |request, answer, only_reads| {
            if !only_reads {
                reads = None;
            } else if let Some(reads) = &mut reads {
                reads.push((request.to_vec(), hash128(answer)));
            }
        })?;
        if let Some(reads) = reads {
            let mut entry = Writer::default();
            entry.len_of(&reads);
            for (request, answer) in &reads {
                entry.blob(request);
                entry.hash(*answer);
            }
            entry.blob(&answer);
            store.put(EntryKind::Depfiles, &key, &entry.bytes);
        } else {
            store.abandon(EntryKind::Depfiles, &key);
        }
        read(&answer)
    }

    /// The answer of a kept `entry`, when each of its reads gives what it
    /// gave then.
    fn unchanged<'a>(&mut self, entry: &'a [u8]) -> Option<&'a [u8]> {
        let mut entry = Reader::new(entry);
        for _ in 0..entry.count() {
            let (request, then) = (entry.blob(), entry.hash());
            if !entry.ok() {
                return None;
            }
            // The store's entry may be damaged, or not of this `hd`: it may
            // make the command read, and nothing else.
            if hash128(&self.machine.read(request)?) != then {
                return None;
            }
        }
        let answer = entry.blob();
        (entry.ok() && entry.at_end()).then_some(answer)
    }

    fn settings(&self, setup: &Setup) -> Result<Vec<u8>, String> {
        let settings = Settings {
            cache: utf8(&self.cache)?,
            toolchain: setup.toolchain,
            windows: cfg!(windows),
            target: setup.target,
            fetches_assets: setup.download.is_some(),
        };
        serde_json::to_vec(&settings).map_err(|e| e.to_string())
    }

    /// An instance, whose first job, its settings, gives nothing.
    fn start(&self, setup: &Setup) -> Result<Box<dyn Front>, String> {
        let settings = self.settings(setup)?;
        (setup.start)()
            .and_then(|mut front| {
                front.run(settings, Given::Unit(Box::default()), &mut |_| Vec::new())?;
                Ok(front)
            })
            .map_err(|why| failed(&why))
    }

    /// Runs `job`, telling `seen` each request, its answer and whether it
    /// only read.
    fn answer(&mut self, job: Vec<u8>, seen: &mut Seen<'_>) -> Result<Vec<u8>, String> {
        let setup = setup()?;
        let mut front = match self.front.take() {
            Some(front) => front,
            None => self.start(setup)?,
        };
        let machine = &mut self.machine;
        let mut serve = |request: &[u8]| {
            let served = machine.serve(request);
            seen(request, &served.answer, served.reads);
            served.answer
        };
        let given = front
            .run(job, Given::Unit(Box::default()), &mut serve)
            // The instance is gone; the next job starts another.
            .map_err(|why| failed(&why))?;
        self.front = Some(front);
        match given {
            Given::Unit(columns) => {
                let [answer, ..] = *columns;
                answer.ok_or_else(|| failed("it gave no answer"))
            }
            // ruled out: a job's columns stay the kind it was given.
            Given::Syntax(_) => Err(failed("its answer is a file's")),
        }
    }

    /// Selects versions for `members`, the packages a command works on
    /// first, as `hd.sum` holds `sum` (Version Selection,
    /// `module.select.*`). `edited` is read in place of a member's
    /// `hd.toml`, so that a command writes nothing before selection
    /// succeeds (`cli.dep.unchanged-on-error`).
    pub fn select(
        &mut self,
        members: &[PathBuf],
        edited: Option<Edits<'_>>,
        sum: &Sum,
        mode: Mode,
    ) -> Result<Selection, String> {
        let members = members
            .iter()
            .map(|m| utf8(m).map(str::to_owned))
            .collect::<Result<Vec<_>, _>>()?;
        self.kept(&Job::Select {
            members: &members,
            edited,
            entries: &sum.entries,
            mode,
        })
    }

    /// Loads the packages in `directories`, each with every package it
    /// reaches. `edited` is as [`Remote::select`]'s.
    pub fn load(
        &mut self,
        directories: &[&Path],
        edited: Option<Edits<'_>>,
        mode: Mode,
    ) -> Result<Loaded, String> {
        let directories = directories
            .iter()
            .map(|d| utf8(d))
            .collect::<Result<Vec<_>, _>>()?;
        self.kept(&Job::Load {
            directories: &directories,
            edited,
            mode,
        })
    }

    /// The file of each C library, or why it has none (`cli.host.c.file`).
    /// `pins` holds the lines of `hd.sum`.
    pub fn libraries(
        &mut self,
        wanted: &[Wanted<'_>],
        pins: &BTreeMap<String, String>,
    ) -> Result<Vec<Result<PathBuf, Refusal>>, String> {
        self.kept(&Job::Libraries {
            wanted,
            entries: pins,
        })
    }

    /// Fetches each C library that is neither committed nor cached, and
    /// gives the lines that `hd.sum` lacks (`cli.host.c.asset.*`).
    pub fn fetch_libraries(
        &mut self,
        wanted: &[Wanted<'_>],
        pins: &BTreeMap<String, String>,
    ) -> Result<Result<BTreeMap<String, String>, Refusal>, String> {
        self.run(&Job::FetchLibraries {
            wanted,
            entries: pins,
        })
    }

    /// Plans `hd add` of the targets `words` (`cli.dep.add.*`); paths are
    /// relative to the directory `from`.
    pub fn add(
        &mut self,
        package: Edits<'_>,
        words: &[String],
        name: Option<&str>,
        dev: bool,
        from: &Path,
    ) -> Result<Change, Refused> {
        let from = utf8(from).map_err(stage)?;
        self.change(&Job::Add {
            package,
            words,
            name,
            dev,
            from,
        })
    }

    /// Plans `hd update [NAME[@QUERY]]` (`cli.dep.update.*`).
    pub fn update(
        &mut self,
        package: Edits<'_>,
        name: Option<&str>,
        query: Option<&str>,
    ) -> Result<Change, Refused> {
        self.change(&Job::Update {
            package,
            name,
            query,
        })
    }

    /// Plans `hd remove NAME` (`cli.dep.remove`).
    pub fn remove(&mut self, package: Edits<'_>, name: &str) -> Result<Change, Refused> {
        self.change(&Job::Remove { package, name })
    }

    fn change(&mut self, job: &Job<'_>) -> Result<Change, Refused> {
        self.run::<Result<Change, Refused>>(job).map_err(stage)?
    }

    /// The package that the target `word` of `hd install` names, fetched
    /// with its dependencies when it is not a directory (`cli.install.*`).
    pub fn install_source(&mut self, word: &str) -> Result<Installed, String> {
        self.run::<Result<Installed, String>>(&Job::Install { word })?
    }

    /// The template that `word` names, for a package named `name`
    /// (`cli.new.template.*`).
    pub fn template(&mut self, word: &str, name: &str) -> Result<Template, String> {
        self.run::<Result<Template, String>>(&Job::Template { word, name })?
    }
}

/// A failure of the stage, as a command's.
fn stage(message: String) -> Refused {
    Refused {
        code: None,
        message,
        usage: true,
    }
}

fn read<T: DeserializeOwned>(answer: &[u8]) -> Result<T, String> {
    serde_json::from_slice(answer).map_err(|e| failed(&format!("its answer does not read: {e}")))
}

/// Runs `job` on the instance that serves this process's jobs about texts,
/// which need no version cache.
fn shared<T>(job: impl FnOnce(&mut Remote) -> Result<T, String>) -> Result<T, String> {
    static SHARED: Mutex<Option<Remote>> = Mutex::new(None);
    let mut shared = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
    job(shared.get_or_insert_with(|| Remote::new(PathBuf::new())))
}

/// What a command that starts in the directory `start` with the `-p` flags
/// `names` works on.
pub fn targets(start: &Path, names: &[String]) -> Result<Targets, String> {
    let start = utf8(start)?;
    shared(|stage| stage.kept::<Result<_, String>>(&Job::Targets { start, names }))?
}

/// The member that `hd run NAME` runs in the directory `start` with the
/// `-p` flags `names`, or `None` where it runs the package around it.
pub fn member_to_run(
    start: &Path,
    names: &[String],
    name: Option<&str>,
) -> Result<Option<PathBuf>, String> {
    let start = utf8(start)?;
    shared(|stage| stage.kept::<Result<_, String>>(&Job::MemberToRun { start, names, name }))?
}

/// Whose the file at the absolute `path` is. The command line wrote its
/// directory as `written`.
pub fn file_in(path: &Path, written: &Path) -> Result<FileIn, String> {
    let (path, written) = (utf8(path)?, utf8(written)?);
    shared(|stage| stage.kept(&Job::File { path, written }))
}

/// The files of the package in `directory`, for the formatter: a source
/// file that is a link to nothing is an error.
pub fn sources(directory: &Path) -> Result<Sources, String> {
    let directory = utf8(directory)?;
    shared(|stage| stage.kept::<Result<_, String>>(&Job::Sources { directory }))?
}

/// Reads an `hd.toml`. When the stage itself fails, the error says so.
///
/// cost: the first call with a text reads it, or its kept answer; a command
/// asks for one manifest many times, and each later call copies the facts.
pub fn parse_manifest(text: &str) -> Result<Read, ManifestError> {
    type Known = HashMap<Hash128, Result<Read, ManifestError>>;
    static KNOWN: Mutex<Option<Known>> = Mutex::new(None);
    let known = || KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    let key = hash128(text.as_bytes());
    if let Some(read) = known().as_ref().and_then(|known| known.get(&key)) {
        return read.clone();
    }
    let read = read_manifest(text)?;
    known().get_or_insert_default().insert(key, read.clone());
    read
}

fn read_manifest(text: &str) -> Result<Result<Read, ManifestError>, ManifestError> {
    shared(|stage| stage.kept(&Job::Manifest { text })).map_err(|message| ManifestError {
        message,
        line: 1,
        column: 1,
    })
}

/// Why a grant for `key` breaks `cli.cap.table.keys.with-package-host` or
/// `cli.cap.value.unscoped` (or their flag forms), if it does.
#[must_use]
pub fn grant_problem(key: &str, grant: &hd_project::Grant) -> Option<String> {
    shared(|stage| stage.kept(&Job::GrantProblem { key, grant })).unwrap_or_else(Some)
}

/// The text of a workspace's `hd.toml` with `entry` in its list `key`, or
/// `None` when it has no such list to add to.
pub fn add_to_workspace_list(text: &str, key: &str, entry: &str) -> Result<Option<String>, String> {
    shared(|stage| stage.run(&Job::AddToWorkspace { text, key, entry }))
}

/// Where an `hd.toml` lists the capabilities `names`, a byte offset, and
/// the text to put there; those of tests and tasks when `development`.
pub fn capability_insertion(
    text: &str,
    names: &[String],
    development: bool,
) -> Result<Option<(usize, String)>, String> {
    shared(|stage| {
        stage.run(&Job::AddCapabilities {
            text,
            names,
            development,
        })
    })
}

/// Whether `text` is a version (`module.version.tag`).
pub fn is_version(text: &str) -> Result<bool, String> {
    shared(|stage| stage.run(&Job::IsVersion { text }))
}

/// The version of the package in a directory of a worktree, if a tag of
/// its commit gives one.
pub fn package_version(directory: &Path) -> Result<Option<String>, String> {
    let directory = utf8(directory)?;
    shared(|stage| stage.run::<Result<Option<String>, String>>(&Job::PackageVersion { directory }))?
}

/// Tags the package in a directory of a worktree with `version`, and gives
/// the tag (`cli.release.*`).
pub fn tag_package(directory: &Path, version: &str) -> Result<String, String> {
    let directory = utf8(directory)?;
    shared(|stage| stage.run::<Result<String, String>>(&Job::TagPackage { directory, version }))?
}

impl Sum {
    /// Reads an `hd.sum` (`module.sum.*`). When the stage itself fails, the
    /// error says so, at the first line.
    pub fn parse(text: &str) -> Result<Sum, SumError> {
        if text.is_empty() {
            return Ok(Sum::default());
        }
        shared(|stage| stage.kept::<Result<_, SumError>>(&Job::ReadSum { text }))
            .unwrap_or_else(|message| Err(SumError { line: 1, message }))
            .map(|entries| Sum { entries })
    }

    /// The text of the file.
    pub fn text(&self) -> Result<String, String> {
        if self.entries.is_empty() {
            return Ok(String::new());
        }
        shared(|stage| {
            stage.run(&Job::WriteSum {
                entries: &self.entries,
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use hd_base::wire::Writer;
    use hd_base::{Hash128, hash128};
    use hd_testkit::Scratch;

    use super::Remote;
    use crate::machine::DONE;

    /// A kept entry of one request, which gave `then`, and the answer `ok`.
    fn entry(request: &[u8], then: Hash128) -> Vec<u8> {
        let mut entry = Writer::default();
        entry.len_of(&[()]);
        entry.blob(request);
        entry.hash(then);
        entry.blob(b"ok");
        entry.bytes
    }

    #[test]
    fn a_kept_entry_makes_the_command_do_nothing_but_read() {
        let target = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp");
        let dir = Scratch::new(target, "hd-deps-damaged-entry");
        let file = dir.join("file");
        let path = serde_json::to_string(&file).unwrap();
        let mut remote = Remote::new(dir.join("cache"));
        // What a write that succeeds gives.
        let done = hash128(&[DONE]);

        let write = format!("{{\"Write\":{{\"path\":{path}}}}}\ntext");
        assert_eq!(remote.unchanged(&entry(write.as_bytes(), done)), None);
        assert!(!file.exists(), "it wrote");

        std::fs::write(&file, "text").unwrap();
        let deletion = format!("{{\"RemoveTree\":{{\"path\":{path}}}}}");
        assert_eq!(remote.unchanged(&entry(deletion.as_bytes(), done)), None);
        assert!(file.exists(), "it removed the file");

        let read = format!("{{\"Read\":{{\"path\":{path}}}}}");
        let kept = entry(read.as_bytes(), hash128(&[&[DONE][..], b"text"].concat()));
        assert_eq!(remote.unchanged(&kept), Some(&b"ok"[..]));
    }
}
