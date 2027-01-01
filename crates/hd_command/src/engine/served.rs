//! The program that serves the host calls of a run that may not make them itself
//! (`hd_host::served`): `std.remote.serve_calls`, compiled by this `hd`.
//!
//! A release holds its image beside those of the stages (`lib/stages/`, [`ship`]),
//! so no run waits for it. It is no stage of `selfhost/STAGES`: stage0 compiles
//! those with the std of the last release, and this program is this release's std.
//! So the new `hd` makes it, as the new compiler of Go builds the std that a
//! release of Go has. Where no image of this `hd`'s own key is there, as in a
//! checkout, the first run that needs one compiles it and the cache keeps it.
//!
//! The image is code that runs with the grants of the run it serves. It is looked
//! for only where the stages' images are, and run only if the key inside it is
//! [`key`].
//!
//! Cost: one look at a file; without a release's image, the first time that a
//! cache sees this `hd`, one compile, one or two seconds.

use std::path::{Path, PathBuf};

use hd_base::{Hash128, StableHasher};

const PROGRAM: &str = include_str!("served.hd");

const MANIFEST: &str = "[package]
name = \"served\"

[capabilities]
Net = true
";

/// The key of the image that `compiler` makes with the standard library `std` for
/// the engine `engine`, which has the target and the level of processors in its
/// key.
fn key_of(compiler: &str, std: Hash128, engine: Hash128) -> Hash128 {
    let mut h = StableHasher::new("served-v2");
    h.str(compiler);
    h.hash(std);
    h.hash(engine);
    h.str(MANIFEST);
    h.str(PROGRAM);
    h.finish()
}

/// The key of this `hd`'s image, and the image's file name.
fn key() -> Result<(Hash128, String), String> {
    let key = key_of(
        &hd_driver::compiler(),
        crate::stdlib::library()?.hash,
        super::in_process::native_key(false)?,
    );
    Ok((key, format!("served-{:032x}.native", key.0)))
}

/// The image's file, made now if neither the release nor the cache has it.
pub(crate) fn image() -> Result<PathBuf, String> {
    let (key, name) = key()?;
    crate::selfhost::image_file(key, &name, || made(key, None))
}

/// Writes the image to the release's folder `dir`, whose stages compile it. One
/// that is there whole stays.
pub(crate) fn ship(dir: &Path) -> Result<(), String> {
    let (key, name) = key()?;
    let path = dir.join(name);
    if super::has_stage_image(&path, key) {
        return Ok(());
    }
    let dir = hd_base::path::canonicalize(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    crate::publish(&path, &made(key, Some(&dir))?)
}

/// The image, under `key`, compiled by the stages of the folder `stages`, or else
/// by this `hd`'s.
fn made(key: Hash128, stages: Option<&Path>) -> Result<Vec<u8>, String> {
    let since = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("hd-served-{}-{since}", std::process::id()));
    let built = build(&dir, stages);
    // What is left takes a little room until the system clears it.
    let _ = std::fs::remove_dir_all(&dir);
    hd_run::artifact::with_key(built?, key)
}

/// Compiles the program in the new folder `dir`, as `hd build` does.
fn build(dir: &Path, stages: Option<&Path>) -> Result<Vec<u8>, String> {
    let why = |e: std::io::Error| format!("{}: {e}", dir.display());
    // The image is code, so no other user may have made the folder or write to it.
    let mut make = std::fs::DirBuilder::new();
    std::os::unix::fs::DirBuilderExt::mode(&mut make, 0o700);
    make.create(dir).map_err(why)?;
    std::fs::create_dir(dir.join("src")).map_err(why)?;
    std::fs::write(dir.join("hd.toml"), MANIFEST).map_err(why)?;
    std::fs::write(dir.join("src/main.hd"), PROGRAM).map_err(why)?;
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
    if let Some(stages) = stages {
        command.env("HD_STAGES", stages);
    }
    // The Ctrl-C of a terminal cancels the input that waits, not this.
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    // cost: one process, and only for a release or the first run that finds no image.
    let built = command.output().map_err(why)?;
    if !built.status.success() {
        return Err(String::from_utf8_lossy(&built.stderr).trim().to_owned());
    }
    std::fs::read(dir.join("build/release/served.native")).map_err(why)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Another compiler, std or target has an image of its own.
    #[test]
    fn what_makes_the_image_is_in_its_key() {
        let hash = |text: &str| hd_base::hash128(text.as_bytes());
        let key = key_of("hd 0 a", hash("std"), hash("engine"));
        for other in [
            key_of("hd 0 b", hash("std"), hash("engine")),
            key_of("hd 0 a", hash("std, edited"), hash("engine")),
            key_of("hd 0 a", hash("std"), hash("another engine")),
        ] {
            assert_ne!(key, other);
        }
    }
}
