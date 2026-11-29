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
        })
    }

    /// The same destination for a child whose guest runs in this process.
    pub fn writer(&self, error: bool) -> io::Result<Box<dyn Write + Send>> {
        Ok(match self {
            Self::Inherit if error => Box::new(io::stderr()),
            Self::Inherit => Box::new(io::stdout()),
            Self::Null => Box::new(io::sink()),
            Self::Append(path) => Box::new(append(path)?),
        })
    }
}
