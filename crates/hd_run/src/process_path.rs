//! Shared executable candidate search for Process lookup and command starts.
//!
//! Callers supply the directory iterator and Windows extensions. This module
//! neither reads the environment nor chooses implicit search locations. The
//! first executable wins, without listing directories or cleaning away `..`.
//! Reference: Go `os/exec`'s `findExecutable` and ordered `LookPath` traversal.

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};

/// Finds the first executable among the supplied directories. A name containing
/// a directory bypasses the search. `cwd` is the guest's logical directory.
///
/// Cost: one candidate probe per consumed directory/extension, plus their path
/// bytes; no retained state, directory enumeration or native recursion.
///
/// # Errors
/// Permission refusal when no candidate can execute, malformed names, or an OS
/// failure other than a missing candidate. Missing candidates return `None`.
pub fn find(
    program: &OsStr,
    cwd: &Path,
    directories: impl IntoIterator<Item = PathBuf>,
    extensions: &[OsString],
) -> io::Result<Option<PathBuf>> {
    find_with(program, cwd, directories, extensions, executable)
}

fn find_with(
    program: &OsStr,
    cwd: &Path,
    directories: impl IntoIterator<Item = PathBuf>,
    extensions: &[OsString],
    mut probe: impl FnMut(&Path) -> io::Result<bool>,
) -> io::Result<Option<PathBuf>> {
    if program.is_empty() {
        return Ok(None);
    }
    let bytes = program.as_encoded_bytes();
    if bytes.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "program name contains a NUL byte",
        ));
    }
    let direct = bytes.contains(&b'/')
        || (cfg!(windows) && (bytes.contains(&b'\\') || bytes.contains(&b':')));
    if direct {
        return candidate(anchor(Path::new(program), cwd), extensions, &mut probe);
    }
    let mut denied = None;
    for directory in directories {
        match candidate(
            anchor(&directory.join(program), cwd),
            extensions,
            &mut probe,
        ) {
            Ok(Some(found)) => return Ok(Some(found)),
            Ok(None) => {}
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => denied = Some(error),
            Err(error) => return Err(error),
        }
    }
    match denied {
        Some(error) => Err(error),
        None => Ok(None),
    }
}

fn anchor(path: &Path, cwd: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        let mut parts = path.components();
        if let Some(Component::Prefix(prefix)) = parts.next()
            && let Prefix::Disk(drive) = prefix.kind()
            && !path.has_root()
        {
            let base_drive = match cwd.components().next() {
                Some(Component::Prefix(base)) => match base.kind() {
                    Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => Some(drive),
                    _ => None,
                },
                _ => None,
            };
            // Same-drive relative paths use the guest cwd. Other drives keep
            // their OS per-drive cwd; don't invent a root or change the process.
            return if base_drive.is_some_and(|base| base.eq_ignore_ascii_case(&drive)) {
                cwd.join(parts.as_path())
            } else {
                path.to_owned()
            };
        }
    }
    cwd.join(path)
}

#[cfg(not(windows))]
fn candidate(
    path: PathBuf,
    _extensions: &[OsString],
    probe: &mut impl FnMut(&Path) -> io::Result<bool>,
) -> io::Result<Option<PathBuf>> {
    probe(&path).map(|found| found.then_some(path))
}

#[cfg(windows)]
fn candidate(
    path: PathBuf,
    extensions: &[OsString],
    probe: &mut impl FnMut(&Path) -> io::Result<bool>,
) -> io::Result<Option<PathBuf>> {
    let bytes = path.as_os_str().as_encoded_bytes();
    let separator = bytes.iter().rposition(|b| matches!(b, b'/' | b'\\' | b':'));
    let has_extension = bytes
        .iter()
        .rposition(|b| *b == b'.')
        .is_some_and(|dot| separator.is_none_or(|separator| dot > separator));
    let mut denied = None;
    let mut check = |path: &Path| match probe(path) {
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            denied = Some(error);
            Ok(false)
        }
        result => result,
    };
    if (has_extension || extensions.is_empty()) && check(&path)? {
        return Ok(Some(path));
    }
    for extension in extensions {
        let mut name = path.as_os_str().to_owned();
        name.push(extension);
        let with_extension = PathBuf::from(name);
        if check(&with_extension)? {
            return Ok(Some(with_extension));
        }
    }
    match denied {
        Some(error) => Err(error),
        None => Ok(None),
    }
}

fn executable(path: &Path) -> io::Result<bool> {
    let metadata = match std::fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            return Ok(false);
        }
        Err(error) => return Err(error),
    };
    if !metadata.is_file() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    #[cfg(unix)]
    rustix::fs::access(path, rustix::fs::Access::EXEC_OK).map_err(io::Error::from)?;
    Ok(true)
}

/// Searches the inherited environment with the command's ordered overrides.
/// Reads only PATH/PATHEXT; an absent or empty PATH supplies no directories.
/// Cost: O(environment override bytes + consumed candidate path bytes/probes).
pub fn resolve(
    program: &OsStr,
    cwd: &Path,
    overrides: &[(String, Option<String>)],
    cleared: bool,
) -> io::Result<Option<PathBuf>> {
    let variable = |name: &str| {
        overrides
            .iter()
            .rev()
            .find(|(key, _)| {
                if cfg!(windows) {
                    key.eq_ignore_ascii_case(name)
                } else {
                    key == name
                }
            })
            .map_or_else(
                || {
                    if cleared {
                        None
                    } else {
                        std::env::var_os(name)
                    }
                },
                |(_, value)| value.as_ref().map(OsString::from),
            )
    };
    let path = variable("PATH");
    let directories = path
        .as_deref()
        .filter(|p| !p.is_empty())
        .map(std::env::split_paths)
        .into_iter()
        .flatten();
    #[cfg(windows)]
    let extensions: Vec<OsString> = variable("PATHEXT").map_or_else(Vec::new, |value| {
        value
            .to_string_lossy()
            .split(';')
            .filter(|ext| !ext.is_empty())
            .map(OsString::from)
            .collect()
    });
    #[cfg(not(windows))]
    let extensions = Vec::new();
    find(program, cwd, directories, &extensions)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_probe_accepts_the_running_executable_and_refuses_directories() {
        let executable = std::env::current_exe().unwrap();
        let cwd = Path::new(env!("CARGO_MANIFEST_DIR"));
        assert_eq!(
            find(executable.as_os_str(), cwd, [], &[]).unwrap(),
            Some(executable)
        );
        let error = find(cwd.as_os_str(), cwd, [], &[]).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    }

    #[test]
    fn first_success_stops_the_search_and_missing_work_is_linear() {
        for width in [100, 1000] {
            let directories = (0..width).map(|i| PathBuf::from(format!("directory-{i}")));
            let mut calls = 0;
            let found = find_with(
                OsStr::new("tool"),
                Path::new("root"),
                directories,
                &[],
                |_| {
                    calls += 1;
                    Ok(false)
                },
            )
            .unwrap();
            assert_eq!(found, None);
            assert_eq!(calls, width);
        }
        let mut calls = 0;
        let found = find_with(
            OsStr::new("tool"),
            Path::new("root"),
            (0..1000).map(|i| PathBuf::from(format!("directory-{i}"))),
            &[],
            |_| {
                calls += 1;
                Ok(calls == 3)
            },
        )
        .unwrap();
        assert_eq!(calls, 3);
        assert_eq!(
            found,
            Some(Path::new("root").join("directory-2").join("tool"))
        );
    }

    #[test]
    fn explicit_paths_bypass_the_directory_iterator_and_preserve_parent_components() {
        let directories = std::iter::from_fn(|| panic!("an explicit path searched PATH"));
        let expected = Path::new("root").join("linked/../tool");
        let found = find_with(
            OsStr::new("linked/../tool"),
            Path::new("root"),
            directories,
            &[],
            |path| {
                assert_eq!(path, expected);
                Ok(true)
            },
        )
        .unwrap();
        assert_eq!(found, Some(expected));
    }

    #[cfg(windows)]
    #[test]
    fn windows_extensions_and_root_forms_keep_their_candidate_order() {
        for (program, directories, expected) in [
            (
                "tool",
                vec![PathBuf::from("bin")],
                "C:\\guest\\bin\\tool.CMD",
            ),
            ("C:tool", vec![], "C:\\guest\\tool.CMD"),
            ("D:tool", vec![], "D:tool.CMD"),
            ("\\tool", vec![], "C:\\tool.CMD"),
            (
                "\\\\server\\share\\tool",
                vec![],
                "\\\\server\\share\\tool.CMD",
            ),
            (
                "\\\\?\\C:\\linked\\..\\tool",
                vec![],
                "\\\\?\\C:\\linked\\..\\tool.CMD",
            ),
        ] {
            let mut seen = Vec::new();
            let found = find_with(
                OsStr::new(program),
                Path::new("C:\\guest"),
                directories,
                &[OsString::from(".CMD"), OsString::from(".EXE")],
                |path| {
                    seen.push(path.to_owned());
                    Ok(path == Path::new(expected))
                },
            )
            .unwrap();
            assert_eq!(found, Some(PathBuf::from(expected)));
            assert_eq!(seen, [PathBuf::from(expected)]);
        }
    }

    #[test]
    fn permission_failures_do_not_hide_later_candidates_or_genuine_io_failures() {
        let mut calls = 0;
        let found = find_with(
            OsStr::new("tool"),
            Path::new("root"),
            [PathBuf::from("one"), PathBuf::from("two")],
            &[],
            |_| {
                calls += 1;
                if calls == 1 {
                    Err(io::ErrorKind::PermissionDenied.into())
                } else {
                    Ok(true)
                }
            },
        )
        .unwrap();
        assert_eq!(found, Some(Path::new("root").join("two/tool")));
        let error = find_with(
            OsStr::new("tool"),
            Path::new("root"),
            [PathBuf::from("one"), PathBuf::from("two")],
            &[],
            |_| Err(io::ErrorKind::Other.into()),
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Other);
    }
}
