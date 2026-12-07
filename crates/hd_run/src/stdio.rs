//! Output destinations shared by native children and the Node process launcher.
//! File-backed streams use OS append descriptors, like Rust's file-backed Stdio.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::Stdio;

/// An explicit output destination, with paths resolved in the caller's directory.
#[derive(Clone, Debug)]
pub enum Destination {
    Inherit,
    Null,
    Append(PathBuf),
    File(std::sync::Arc<File>),
}

fn append(path: &std::path::Path) -> io::Result<File> {
    OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
        .map_err(|error| {
            io::Error::other(format!(
                "cannot open output path {}: {error}",
                path.display()
            ))
        })
}

impl Destination {
    /// A descriptor for an OS child; only file destinations perform an open.
    pub fn process(&self) -> io::Result<Stdio> {
        Ok(match self {
            Self::Inherit => Stdio::inherit(),
            Self::Null => Stdio::null(),
            Self::Append(path) => Stdio::from(append(path)?),
            Self::File(file) => Stdio::from(file.try_clone()?),
        })
    }

    /// The same destination for a child whose guest runs in this process.
    pub fn writer(&self, error: bool) -> io::Result<Box<dyn Write + Send>> {
        Ok(match self {
            Self::Inherit if error => Box::new(io::stderr()),
            Self::Inherit => Box::new(io::stdout()),
            Self::Null => Box::new(io::sink()),
            Self::Append(path) => Box::new(append(path)?),
            Self::File(file) => Box::new(file.try_clone()?),
        })
    }
}

/// The two output descriptors share one endpoint; capture has one reader.
pub struct MergedOutput {
    pub stdout: Stdio,
    pub stderr: Stdio,
    pub reader: Option<File>,
}

/// Prepare actual descriptor sharing before spawn, following Rust's pipe and
/// owned descriptor conversions. Cost: one pipe/duplicate, or one file open
/// and duplicate; no separate captures or userspace forwarding.
pub fn merged_output(destination: Option<&Destination>, capture: bool) -> io::Result<MergedOutput> {
    let (stdout, stderr, reader) = match destination {
        Some(Destination::File(file)) => (
            Stdio::from(file.try_clone()?),
            Stdio::from(file.try_clone()?),
            None,
        ),
        Some(Destination::Append(path)) => {
            let file = append(path)?;
            (Stdio::from(file.try_clone()?), Stdio::from(file), None)
        }
        Some(Destination::Null) => (Stdio::null(), Stdio::null(), None),
        Some(Destination::Inherit) => (Stdio::from(io::stdout()), Stdio::from(io::stdout()), None),
        None if !capture => (Stdio::from(io::stdout()), Stdio::from(io::stdout()), None),
        None => {
            let (reader, writer) = hd_base::process::pipe()?;
            #[cfg(windows)]
            let reader = std::os::windows::io::OwnedHandle::from(reader);
            #[cfg(not(windows))]
            let reader = std::os::fd::OwnedFd::from(reader);
            let reader = File::from(reader);
            (
                Stdio::from(writer.try_clone()?),
                Stdio::from(writer),
                Some(reader),
            )
        }
    };
    Ok(MergedOutput {
        stdout,
        stderr,
        reader,
    })
}
