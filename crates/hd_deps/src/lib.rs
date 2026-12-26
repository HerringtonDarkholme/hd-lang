#![forbid(unsafe_code)]
//! `hd_deps`: a package's manifest, its lock file and its remote
//! dependencies (`spec/cli/command-line.md`, Dependencies;
//! `spec/lang/10-modules.md`, Version Selection and Integrity). The
//! package stage, `selfhost/src/project` and `selfhost/src/deps`, does the
//! work; this crate gives it jobs ([`stage`]) and does for it what only the
//! system can: files, `git` processes and file locks.

pub mod cache;
mod machine;
mod process;
pub mod stage;
pub mod stdlib;
mod wire;

pub use cache::{Cache, Scratch};
pub use stage::{
    Remote, Setup, add_to_workspace_list, capability_insertion, file_in, grant_problem, install,
    is_version, member_to_run, package_version, parse_manifest, sources, tag_package, targets,
};
pub use wire::{
    Change, Edits, Fetched, FileIn, Files, Installed, Loaded, ManifestError, ManifestProblem,
    Member, Mode, Package, Place, Problem, Program, Read, Refusal, Refused, Report, Runnable,
    Selection, Single, Sources, Start, Sum, SumError, Targets, Template, Wanted,
};
