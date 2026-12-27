use std::io;
use std::path::Path;
use std::time::Instant;

use crate::abi::{self, Entry, FsError};
use crate::codec::Enc;

use super::api::{Failure, check_deadline, entry, error, named_entry, ok};
use super::durable;
use super::io::{open, read, write};
use super::sandbox::{Place, Sandbox, below_a_file};

/// A guest path against the case's directory. An empty argument stays
/// empty: Node rejects it instead of treating it as the working directory.
/// Absolute paths are unchanged by join.
pub(crate) fn at(cwd: &Path, path: &str) -> std::path::PathBuf {
    if path.is_empty() {
        std::path::PathBuf::new()
    } else {
        cwd.join(path)
    }
}

/// Where and under what limits a call runs.
#[derive(Clone, Copy)]
pub struct Env<'a> {
    pub cwd: &'a Path,
    pub deadline: Option<Instant>,
    /// Set for a call that runs inline: a `remove` or a `rename` first
    /// drops the handles of granted directories it takes away, which
    /// Windows would not let it remove while they are open.
    pub sandbox: Option<&'a Sandbox>,
    /// A durable run's call: it syncs what it changed before it answers
    /// (`durable`).
    pub durable: bool,
}

/// Runs `method` at `place`, the sandbox's place for the guest's `path`
/// (`to` for the destination of a `rename`), and gives its encoded result.
pub fn run(
    method: &str,
    path: &str,
    place: &Place,
    to: Option<&Place>,
    payload: Option<&[u8]>,
    env: Env<'_>,
) -> Result<Enc, Failure> {
    let Env {
        cwd,
        deadline,
        sandbox,
        durable,
    } = env;
    // The directory of each entry a durable call changed: synced once
    // the call succeeded.
    let changed = |places: &[&Place]| {
        if durable {
            durable::holders(places)
        } else {
            Ok(())
        }
    };
    let path_of = || abi::Path(path.to_owned());
    check_deadline(deadline)?;
    Ok(match method {
        "read_bytes" => ok(read(place, deadline)?),
        "read_text" => {
            let bytes = read(place, deadline)?;
            check_deadline(deadline)?;
            match String::from_utf8(bytes) {
                Ok(text) => ok(text),
                Err(_) => error(FsError::InvalidUtf8 { path: path_of() }),
            }
        }
        // `stat` follows a final link, `lstat` reports it (std-fs.read.lstat);
        // a dangling link is `.None` to `stat`, as nothing is there.
        "stat" | "lstat" => {
            let found = if method == "stat" {
                place.metadata()
            } else {
                place.symlink_metadata()
            };
            match found {
                Ok(st) => ok(Some(entry(path, &st))),
                Err(err)
                    if matches!(
                        err.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                    ) =>
                {
                    ok(None::<Entry>)
                }
                Err(err) => {
                    return Err(Failure::new(
                        if method == "stat" { "stat" } else { "lstat" },
                        err,
                    ));
                }
            }
        }
        // A path that is not a link, or where nothing is, is `.None`
        // (std-fs.read.read-link), as `stat` answers a missing path.
        "read_link" => match place.read_link() {
            Ok(target) => ok(Some(abi::Path(target.to_string_lossy().into_owned()))),
            Err(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::InvalidInput
                        | io::ErrorKind::NotFound
                        | io::ErrorKind::NotADirectory
                ) =>
            {
                ok(None::<abi::Path>)
            }
            Err(err) => return Err(Failure::new("readlink", err)),
        },
        "list_dir" => {
            #[cfg(windows)]
            if place.metadata().is_ok_and(|st| !st.dir) {
                return Err(Failure::new("scandir", io::ErrorKind::NotADirectory.into()));
            }
            // Incremental heap ordering allows checks during ordering, not just
            // around one potentially large, uncancellable sort operation.
            let mut names = std::collections::BinaryHeap::new();
            // cost: the running program's own listing, one per its `scandir` call.
            let (dir, entries) = place
                .read_dir()
                .map_err(|err| Failure::new("scandir", below_a_file(place, err)))?;
            for item in entries {
                check_deadline(deadline)?;
                let name = item.map_err(|err| Failure::new("scandir", err))?;
                names.push(std::cmp::Reverse((
                    name.to_string_lossy().into_owned(),
                    name,
                )));
            }
            let under = if path.ends_with('/') {
                path.to_owned()
            } else {
                format!("{path}/")
            };
            let mut found = Vec::new();
            while let Some(std::cmp::Reverse((shown, name))) = names.pop() {
                check_deadline(deadline)?;
                if let Ok(st) = dir.child(&name).symlink_metadata() {
                    found.push(named_entry(&format!("{under}{shown}"), shown, &st));
                }
            }
            ok(found)
        }
        "write_bytes" | "write_text" | "append_text" | "append_bytes" => {
            let append = method.starts_with("append");
            let created = durable && durable::absent(place);
            let mut file = open(place, true, append, deadline)?;
            write(&mut file, payload.unwrap_or_default(), deadline)?;
            if durable {
                durable::file(&file, place.resolved())?;
                if created {
                    changed(&[place])?;
                }
            }
            ok(())
        }
        "create_dir" => {
            place
                .create_dir()
                .map_err(|err| Failure::new("mkdir", below_a_file(place, err)))?;
            changed(&[place])?;
            ok(())
        }
        "remove_file" | "remove_dir" => {
            if let Some(sandbox) = sandbox {
                sandbox.forget(place);
            }
            if method == "remove_file" {
                place
                    .remove_file()
                    .map_err(|err| Failure::new("unlink", below_a_file(place, err)))?;
            } else {
                place
                    .remove_dir()
                    .map_err(|err| Failure::new("rmdir", below_a_file(place, err)))?;
            }
            changed(&[place])?;
            ok(())
        }
        "create_dir_all" => {
            if place.metadata().is_ok_and(|st| !st.dir) {
                error(FsError::NotADirectory { path: path_of() })
            } else if path.is_empty() {
                // std accepts the empty path; Node mkdir does not.
                error(FsError::NotFound { path: path_of() })
            } else {
                let shown = at(cwd, path);
                past_no_dangling_link(&shown).map_err(|err| shown_mkdir_failure(err, cwd, path))?;
                let made = mkdir(place, &shown, deadline)
                    .map_err(|err| shown_mkdir_failure(err, cwd, path))?;
                if durable && let Some(highest) = made {
                    // Each level up to the highest one made: its entry
                    // is new in the directory above it.
                    let mut above: Option<Place> = None;
                    for _ in 0..=highest {
                        let level = above.as_ref().unwrap_or(place);
                        let next = level.parent();
                        durable::holder(level)?;
                        above = next;
                        if above.is_none() {
                            break;
                        }
                    }
                }
                ok(())
            }
        }
        "remove" => {
            let dir = place
                .symlink_metadata()
                .map_err(|err| Failure::new("lstat", err))?
                .dir;
            check_deadline(deadline)?;
            if let Some(sandbox) = sandbox {
                sandbox.forget(place);
            }
            if dir {
                place
                    .remove_dir()
                    .map_err(|err| Failure::new("rmdir", err))?;
            } else {
                place
                    .remove_file()
                    .map_err(|err| Failure::new("unlink", err))?;
            }
            changed(&[place])?;
            ok(())
        }
        "hard_link" => {
            let to = to.ok_or_else(|| Failure::Message("a hard link has no destination".into()))?;
            place
                .hard_link(to)
                .map_err(|err| Failure::new("link", err))?;
            changed(&[to])?;
            ok(())
        }
        "rename" => {
            let to = to.ok_or_else(|| Failure::Message("a rename has no destination".into()))?;
            if let Some(sandbox) = sandbox {
                sandbox.forget(place);
                sandbox.forget(to);
            }
            place
                .rename(to)
                .map_err(|err| Failure::new("rename", err))?;
            changed(&[place, to])?;
            ok(())
        }
        _ => unreachable!("registered filesystem method"),
    })
}

/// Makes the directory at `place` and its missing parents. `shown` is the
/// guest's path at the same depth, which an error names. Gives how many
/// levels above `place` the highest directory it made is (0 for `place`
/// itself), or `None` when it made none.
fn mkdir(place: &Place, shown: &Path, deadline: Option<Instant>) -> Result<Option<usize>, Failure> {
    check_deadline(deadline)?;
    match place.create_dir() {
        Ok(()) => Ok(Some(0)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            if let Some(parent) = place.parent() {
                let above = mkdir(&parent, shown.parent().unwrap_or(shown), deadline)?;
                check_deadline(deadline)?;
                // Retry after the parent exists, including a race with another creator.
                let here = mkdir_finish(place, shown, place.create_dir())?;
                return Ok(above.map(|d| d + 1).or(here.then_some(0)));
            }
            Err(mkdir_failure(shown, err))
        }
        result => Ok(mkdir_finish(place, shown, result)?.then_some(0)),
    }
}

/// Refuses a new directory at or below a link that leads nowhere, as the OS
/// does. A place under a scoped grant is already past the link, so it would be
/// made where the link leads.
///
/// cost: one look at each name of `shown` that does not exist.
fn past_no_dangling_link(shown: &Path) -> Result<(), Failure> {
    let last = (shown.ancestors()).find(|path| path.symlink_metadata().is_ok());
    match last.map(Path::metadata) {
        Some(Err(err)) => Err(mkdir_failure(shown, err)),
        _ => Ok(()),
    }
}

/// Whether `result`, `place`'s `create_dir`, made it; an existing
/// directory there is no error.
fn mkdir_finish(place: &Place, shown: &Path, result: io::Result<()>) -> Result<bool, Failure> {
    match result {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => match place.metadata() {
            Ok(st) if st.dir => Ok(false),
            Ok(_) => Err(mkdir_failure(shown, err)),
            // Node's recursive mkdir follows an existing symlink: a dangling
            // target yields ENOENT, and a loop yields ELOOP, rather than EEXIST.
            Err(err) => Err(mkdir_failure(shown, err)),
        },
        Err(err) => Err(mkdir_failure(shown, err)),
    }
}

fn mkdir_failure(path: &Path, error: io::Error) -> Failure {
    match Failure::new("mkdir", error) {
        Failure::System { error, syscall, .. } => Failure::System {
            error,
            syscall,
            path: Some(path.to_string_lossy().into_owned()),
        },
        refused => refused,
    }
}

fn shown_mkdir_failure(failure: Failure, cwd: &Path, original: &str) -> Failure {
    match failure {
        Failure::System {
            error,
            syscall,
            path: Some(path),
        } if Path::new(original).is_relative() => {
            let failed = Path::new(&path);
            let shown = if failed == cwd.join(original) {
                original.to_owned()
            } else {
                failed
                    .strip_prefix(cwd)
                    .unwrap_or(failed)
                    .to_string_lossy()
                    .into_owned()
            };
            Failure::System {
                error,
                syscall,
                path: Some(shown),
            }
        }
        failure => failure,
    }
}
