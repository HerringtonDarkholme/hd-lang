//! Atomic temporary directories, using tempfile's name/collision algorithm
//! with cap-std directory-relative creation and removal. The host retains an
//! owner only until the path is delivered to the guest. Failed delivery drops
//! that owner; after successful delivery the guest owns cleanup or persistence.
use std::io;
use std::path::{Path, PathBuf};

use hd_run::{Grants, Reach};

use super::api::{self, Start};
use super::sandbox::{Place, Sandbox};
use crate::abi::FsError;

pub struct Directory {
    pub path: PathBuf,
    place: Place,
    armed: bool,
}

impl Drop for Directory {
    fn drop(&mut self) {
        if self.armed {
            let _ = self.place.remove_temp_dir();
        }
    }
}

impl Directory {
    /// Transfer ownership after the encoded path reaches the guest. Like
    /// `tempfile::TempDir::keep`, this only disarms local cleanup.
    pub fn publish(mut self) {
        self.armed = false;
    }
}

/// A durable engine's probe `hd_run::durable::TEMP_NAME`: args
/// `(prefix, Path?)`. Gives the recorded name when there is one, else a
/// fresh name under the temporary root that nothing holds, by tempfile's
/// own drawing (`prefix` and random characters), which the call then
/// makes. Cost: one `lstat` per candidate; tempfile bounds the attempts.
pub(crate) fn draw(args: &[u8]) -> io::Result<PathBuf> {
    let mut d = crate::codec::Dec::new(args);
    let decoded = <(String, Option<crate::abi::Path>) as crate::codec::Wire>::dec(&mut d);
    let (prefix, recorded) = decoded.map_err(|e| io::Error::other(e.to_string()))?;
    if let Some(crate::abi::Path(path)) = recorded {
        return Ok(PathBuf::from(path));
    }
    let root = hd_run::resolve_path(&std::env::temp_dir());
    let drawn = tempfile::Builder::new()
        .prefix(&prefix)
        .disable_cleanup(true)
        .make_in(&root, |candidate| {
            if std::fs::symlink_metadata(candidate).is_ok() {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            Ok(candidate.to_owned())
        })?;
    let (name, path) = drawn.into_parts();
    drop(path); // Nothing was made, and cleanup is disabled.
    Ok(name)
}

/// `create_temp_dir(prefix)`: under a durable run whose engine drew the
/// name first ([`draw`]), `how.temp_name` is that name, and only it is
/// made.
pub(crate) fn create(
    prefix: &str,
    grants: &Grants,
    sandbox: &Sandbox,
    how: api::How,
    cwd: &Path,
) -> hd_engine::Result<Start> {
    let api::How {
        deadline,
        durable,
        temp_name: reserved,
    } = how;
    let root = hd_run::resolve_path(&std::env::temp_dir());
    if root.to_str().is_none() {
        return Ok(Start::Ready(api::error(FsError::Other {
            message: "temporary directory path is not valid UTF-8".into(),
        })));
    }
    let reach = grants.reach("FsWrite", &root, cwd, true);
    if matches!(reach, Reach::Refused { .. }) {
        return Ok(Start::Ready(api::error(FsError::NotGranted {
            path: crate::abi::Path(root.to_string_lossy().into_owned()),
        })));
    }
    if prefix.chars().any(std::path::is_separator) || prefix.contains('\0') {
        return Ok(Start::Ready(api::error(FsError::Other {
            message: "temporary-directory prefix contains a path separator or NUL".into(),
        })));
    }
    let Some(place) = sandbox.place(reach, &root, false) else {
        return Ok(Start::Ready(api::error(FsError::NotGranted {
            path: crate::abi::Path(root.to_string_lossy().into_owned()),
        })));
    };
    // The drawn name, when it is a `prefix` name under this root: made
    // once, as the intent recorded it; any error is the call's.
    let reserved = reserved.filter(|name| {
        name.parent() == Some(root.as_path())
            && name
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(prefix))
    });
    if let Some(name) = reserved {
        let child = place.child(name.file_name().unwrap_or_default());
        if let Err(error) = child.create_private_dir() {
            let shown = name.to_string_lossy();
            return Ok(Start::Ready(api::failure(
                &shown,
                "create_temp_dir",
                &shown,
                &api::Failure::new("mkdir", error),
            )));
        }
        let directory = Directory {
            path: name,
            place: child,
            armed: true,
        };
        return finish(directory, durable, &root, deadline);
    }
    // tempfile bounds collision attempts; each attempt makes one atomic mkdir
    // under the retained grant handle. No retry scans accumulated directories.
    let made = tempfile::Builder::new()
        .prefix(prefix)
        .disable_cleanup(true)
        .make_in(&root, |candidate| {
            api::check_deadline(deadline).map_err(|_| {
                io::Error::new(
                    io::ErrorKind::TimedOut,
                    "temporary-directory creation timed out",
                )
            })?;
            let name = candidate
                .file_name()
                .ok_or_else(|| io::Error::other("temporary-directory candidate has no name"))?;
            let child = place.child(name);
            child.create_private_dir()?;
            Ok(Directory {
                path: candidate.to_owned(),
                place: child,
                armed: true,
            })
        });
    match made {
        Ok(made) => {
            let (directory, path) = made.into_parts();
            drop(path); // Name cleanup is disabled; Directory owns recursive cleanup.
            finish(directory, durable, &root, deadline)
        }
        Err(error) => Ok(Start::Ready(api::failure(
            &root.to_string_lossy(),
            "create_temp_dir",
            &root.to_string_lossy(),
            &api::Failure::new("mkdir", error),
        ))),
    }
}

/// A made temporary directory's answer. A durable run syncs the
/// temporary root first, so the new name survives power loss; on failure
/// the directory is removed.
fn finish(
    directory: Directory,
    durable: bool,
    root: &Path,
    deadline: Option<std::time::Instant>,
) -> hd_engine::Result<Start> {
    if durable && let Err(failure) = super::durable::holder(&directory.place) {
        let shown = root.to_string_lossy();
        return Ok(Start::Ready(api::failure(
            &shown,
            "create_temp_dir",
            &shown,
            &failure,
        )));
    }
    api::check_deadline(deadline).map_err(|_| crate::host::Stop::TimeLimit)?;
    Ok(Start::Temporary(directory))
}
