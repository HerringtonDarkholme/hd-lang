//! Installs the std source tree a published `hd_driver` carries into
//! `$HD_HOME/std/<hash>/` (`HD_HOME` defaults to `~/.hd`) and records that
//! path for `hd` as `HD_INSTALLED_STD` (owner, 2026-12-01). `<hash>` is the
//! manifest's std hash, so versions sit side by side.
//!
//! `hd_driver` passes `DEP_HD_STD_*` from a published package's `std/` and
//! from a checkout's `lib/std` alike, so `cargo install hd-lang` and `cargo
//! install --path crates/hd-lang` both work.
//! Only a release build installs (`cargo install`'s default): the
//! workspace's debug builds and tests of this crate write nothing.
//!
//! A published package makes the images of the compiler's own programs too, in
//! `$HD_HOME/stages/`, as a release holds them in `lib/stages/`: the feature
//! `images`, which `published.toml` adds. Without them the first command
//! compiles those programs.
//!
//! cost: one byte comparison of the F std files (B bytes, now 92 and 2.3 MB)
//! against an installed tree; on a difference one copy, O(F + B), and one
//! rename. A rebuild of the same std writes nothing. The images take 5
//! processor seconds, or a look at each when they are there.

#![allow(unexpected_cfgs, reason = "`published.toml` declares `images`")]

use std::path::{Path, PathBuf};

/// The manifest's name in a std tree (`hd_project::deps::stdlib::MANIFEST`).
const MANIFEST: &str = "hd-std.manifest";

fn main() {
    println!("cargo::rerun-if-env-changed=HD_HOME");
    println!("cargo::rerun-if-env-changed=HOME");
    if std::env::var("PROFILE").as_deref() != Ok("release") {
        return;
    }
    let dep = |key: &str| std::env::var_os(format!("DEP_HD_STD_{key}")).map(PathBuf::from);
    let (Some(root), Some(manifest), Some(hash)) = (dep("ROOT"), dep("MANIFEST"), dep("HASH"))
    else {
        return;
    };
    let Some(home) = std::env::var_os("HD_HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|home| home.join(".hd")))
    else {
        println!("cargo::error=no home directory for the hd std tree; set HD_HOME");
        return;
    };
    #[cfg(feature = "images")]
    images(&home);
    let dest = home.join("std").join(hash);
    // A deleted or edited tree reruns this script, even in a kept target
    // directory, so `cargo install --force hd-lang` restores it.
    println!("cargo::rerun-if-changed={}", dest.display());
    match install(&root, &manifest, &dest) {
        Ok(()) => println!("cargo::rustc-env=HD_INSTALLED_STD={}", dest.display()),
        Err(error) => println!(
            "cargo::error=cannot install the hd std sources to {}: {error}; \
             set HD_HOME to a writable directory",
            dest.display()
        ),
    }
}

/// Makes the image of each program that `hd` runs and `hd_native` does not
/// have as machine code. They are for this machine's kind, so a build for
/// another one makes none, and its `hd` makes them on first use.
#[cfg(feature = "images")]
fn images(home: &Path) {
    use hd_stages_wasmtime::Program;
    if std::env::var_os("HOST") != std::env::var_os("TARGET") {
        return;
    }
    let dir = home.join("stages");
    let programs = Program::RUN.into_iter();
    let programs = programs.filter(|program| !Program::TRANSLATED.contains(program));
    let jobs = std::env::var("NUM_JOBS").ok().and_then(|n| n.parse().ok());
    match hd_stages_wasmtime::write_images(&dir, programs, jobs.unwrap_or(1)) {
        Ok(files) => {
            // A deleted image reruns this script, as a std file does.
            for file in files {
                println!("cargo::rerun-if-changed={}", file.display());
            }
            println!("cargo::rustc-env=HD_INSTALLED_STAGES={}", dir.display());
        }
        Err(error) => println!(
            "cargo::error=cannot make the images of hd's own programs: {error}; \
             set HD_HOME to a writable directory"
        ),
    }
}

/// Builds the tree in a temporary sibling and renames it into place, so a
/// concurrent or interrupted build never leaves `dest` partial.
fn install(root: &Path, manifest: &Path, dest: &Path) -> std::io::Result<()> {
    let manifest = std::fs::read(manifest)?;
    if same_tree(root, &manifest, dest) {
        return Ok(());
    }
    let parent = dest.parent().unwrap_or(dest);
    std::fs::create_dir_all(parent)?;
    let name = dest.file_name().unwrap_or_default().to_string_lossy();
    let pid = std::process::id();
    let temp = parent.join(format!(".{name}.{pid}.new"));
    // Only an interrupted build with this same process id left one.
    let _ = std::fs::remove_dir_all(&temp);
    copy_tree(root, &temp)?;
    std::fs::write(temp.join(MANIFEST), &manifest)?;
    // A damaged tree under this hash moves aside first; it is never edited.
    let stale = parent.join(format!(".{name}.{pid}.old"));
    let moved = std::fs::rename(dest, &stale).is_ok();
    let placed = std::fs::rename(&temp, dest);
    if moved {
        let _ = std::fs::remove_dir_all(&stale);
    }
    match placed {
        Ok(()) => Ok(()),
        // A concurrent build placed the same tree first.
        Err(_) if same_tree(root, &manifest, dest) => std::fs::remove_dir_all(&temp),
        Err(error) => Err(error),
    }
}

/// Whether `dest` holds the manifest and every file of `root`, byte for byte.
fn same_tree(root: &Path, manifest: &[u8], dest: &Path) -> bool {
    std::fs::read(dest.join(MANIFEST)).is_ok_and(|have| have == manifest)
        && files(root).is_ok_and(|files| {
            files.iter().all(|rel| {
                std::fs::read(root.join(rel))
                    .is_ok_and(|want| std::fs::read(dest.join(rel)).is_ok_and(|have| have == want))
            })
        })
}

fn copy_tree(root: &Path, dest: &Path) -> std::io::Result<()> {
    for rel in files(root)? {
        let to = dest.join(&rel);
        if let Some(dir) = to.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::copy(root.join(&rel), to)?;
    }
    Ok(())
}

/// Every file under `root`, relative to it. cost: one listing per directory.
fn files(root: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut pending = vec![PathBuf::new()];
    while let Some(rel) = pending.pop() {
        for entry in std::fs::read_dir(root.join(&rel))? {
            let entry = entry?;
            let path = rel.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                pending.push(path);
            } else {
                out.push(path);
            }
        }
    }
    Ok(out)
}
