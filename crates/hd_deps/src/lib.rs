#![forbid(unsafe_code)]
//! `hd_deps`: what the driver gets of the packages that the program `hd`
//! selected, fetched and listed (`selfhost/src/project`, `selfhost/src/deps`),
//! the std tree on disk, and the removal of a tree with read-only files.

pub mod cache;
#[cfg(feature = "testing")]
pub mod stage;
pub mod stdlib;
mod wire;

#[cfg(feature = "testing")]
pub use stage::{file_in, install, load, parse_manifest, targets};
pub use wire::{
    FileIn, Files, Loaded, ManifestError, ManifestProblem, Member, Program, Read, Refusal, Report,
    Runnable, Single, Start, Targets,
};
