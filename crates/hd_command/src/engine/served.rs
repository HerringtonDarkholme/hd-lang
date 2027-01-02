//! The program that serves the host calls of a run that may not make them itself
//! (`hd_host::served`): `std.remote.serve_calls`, compiled by this `hd` the first
//! time that one needs it, and kept beside the image of hd's own program.
//!
//! Cost: the first time a cache sees this `hd`, one compile, two or three seconds; then
//! one look at a file.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use hd_base::{Hash128, StableHasher};

const PROGRAM: &str = include_str!("served.hd");

const MANIFEST: &str = "[package]
name = \"served\"

[capabilities]
Net = true
Process = true
";

/// What the image depends on: this compiler, its standard library and the
/// program. The engine refuses one that another engine made.
pub(crate) fn key() -> Result<Hash128, String> {
    let mut h = StableHasher::new("served-v1");
    h.str(hd_program::COMPILER);
    h.hash(crate::selfhost::programs()?.hash(hd_program::HD)?);
    h.hash(hd_program::STD_HASH);
    h.hash(super::in_process::native_key(false)?);
    h.str(MANIFEST);
    h.str(PROGRAM);
    Ok(h.finish())
}

pub(crate) fn opened() -> Result<hd_run::artifact::Native, String> {
    hd_run::artifact::Native::open(&image()?)
}

/// One thread compiles the image, and those that want it meanwhile wait for that one.
static BUILDING: Mutex<()> = Mutex::new(());

/// Where the image is.
pub(crate) fn image() -> Result<PathBuf, String> {
    let name = format!("served-{:032x}.native", key()?.0);
    if let Some(found) = crate::selfhost::found(&name) {
        return Ok(found);
    }
    let _one = BUILDING.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(found) = crate::selfhost::found(&name) {
        return Ok(found);
    }
    let since = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("hd-served-{}-{since}", std::process::id()));
    let built = build(&dir);
    // What is left takes a little room until the system clears it.
    let _ = std::fs::remove_dir_all(&dir);
    crate::selfhost::keep_image(&name, &built?);
    crate::selfhost::found(&name).ok_or_else(|| "its image cannot be kept".to_owned())
}

/// Compiles the program in the new folder `dir`, as `hd build` does.
fn build(dir: &Path) -> Result<Vec<u8>, String> {
    let why = |e: std::io::Error| format!("{}: {e}", dir.display());
    // The image is code, so no other user may have made the folder or write to it.
    let mut make = std::fs::DirBuilder::new();
    std::os::unix::fs::DirBuilderExt::mode(&mut make, 0o700);
    make.create(dir).map_err(why)?;
    std::fs::create_dir(dir.join("src")).map_err(why)?;
    std::fs::write(dir.join("hd.toml"), MANIFEST).map_err(why)?;
    std::fs::write(dir.join("src/main.hd"), PROGRAM).map_err(why)?;
    // cost: one process, and only for the first run that needs the image.
    let mut command = std::process::Command::new(std::env::current_exe().map_err(why)?);
    command
        .args([
            "build",
            "--release",
            "--engine",
            "native",
            "--target",
            "native",
        ])
        .args(["--format", "native"])
        .current_dir(dir)
        .env_remove("HD_WORK")
        .env_remove("HD_TRACE")
        .stdin(std::process::Stdio::null());
    // The Ctrl-C of a terminal cancels the input that waits, not this.
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    // cost: one process, and only for the first run that needs the image.
    let built = command.output().map_err(why)?;
    if !built.status.success() {
        return Err(String::from_utf8_lossy(&built.stderr).trim().to_owned());
    }
    std::fs::read(dir.join("build/release/served.native")).map_err(why)
}
