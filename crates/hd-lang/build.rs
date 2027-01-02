//! Installs the std source tree `hd_program` carries into `$HD_HOME/std/<hash>/`
//! (`HD_HOME` defaults to `~/.hd`) and records that path for `hd` as
//! `HD_INSTALLED_STD` (owner, 2026-12-01). `<hash>` is the manifest's std hash,
//! so versions sit side by side.
//!
//! `hd_program` passes `DEP_HD_PROGRAM_STD_*` from a published package's `std/` and
//! from a checkout's `lib/std` alike, so `cargo install hd-lang` and `cargo
//! install --path crates/hd-lang` both work.
//! Only a release build installs (`cargo install`'s default): the
//! workspace's debug builds and tests of this crate write nothing.
//!
//! A published package also installs its programs into `$HD_HOME/stages/<digest>/`:
//! their images, which it makes here (`images` feature, added by `published.toml`),
//! or their modules for another kind of machine, whose first command makes the
//! images. A checkout build does not pass `DEP_HD_PROGRAM_DIR`, so
//! editing `selfhost/` never reruns this script.
//!
//! cost: one byte comparison of the F std files (B bytes, now 92 and 2.3 MB)
//! against an installed tree; on a difference one copy, O(F + B), and one
//! rename. A rebuild of the same std writes nothing. The images take 20
//! processor seconds, or a look at each when they are there.

#![allow(unexpected_cfgs, reason = "`published.toml` declares `images`")]

use std::path::{Path, PathBuf};

/// The manifest's name in a std tree (`hd_program::STD_MANIFEST`).
const MANIFEST: &str = "hd-std.manifest";
/// The manifest's name in a folder of programs (`hd_program::MANIFEST`).
const STAGES_MANIFEST: &str = "hd-stages.manifest";

fn main() {
    println!("cargo::rerun-if-env-changed=HD_HOME");
    println!("cargo::rerun-if-env-changed=HOME");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo::rustc-link-arg-bin=hd-runtime=-Wl,-headerpad,0x100");
        println!("cargo::rustc-link-arg-bin=hd-runtime-offline=-Wl,-headerpad,0x100");
    }
    // Workspace debug builds and tests write nothing to `~/.hd`. Published
    // packages carry `DEP_HD_PROGRAM_DIR` and install in every profile,
    // including `cargo install --debug`.
    let published = std::env::var_os("DEP_HD_PROGRAM_DIR").is_some();
    if !published && std::env::var("PROFILE").as_deref() != Ok("release") {
        return;
    }
    let dep = |key: &str| std::env::var_os(format!("DEP_HD_PROGRAM_STD_{key}")).map(PathBuf::from);
    let (Some(root), Some(manifest), Some(hash)) = (dep("ROOT"), dep("MANIFEST"), dep("HASH"))
    else {
        return;
    };
    let Some(home) = std::env::var_os("HD_HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|h| h.join(".hd")))
    else {
        println!("cargo::error=no home directory for the hd std tree; set HD_HOME");
        return;
    };
    if let Err(e) = install_stages(&home) {
        println!("cargo::error={e}");
    }
    let dest = home.join("std").join(hash);
    // A deleted or edited tree reruns this script, even in a kept target
    // directory, so `cargo install --force hd-lang` restores it.
    println!("cargo::rerun-if-changed={}", dest.display());
    match std::fs::read(&manifest).and_then(|bytes| {
        let pairs: Vec<_> = files(&root)?
            .into_iter()
            .map(|r| (root.join(&r), r))
            .collect();
        place(&pairs, MANIFEST, &bytes, &dest)
    }) {
        Ok(()) => println!("cargo::rustc-env=HD_INSTALLED_STD={}", dest.display()),
        Err(e) => println!(
            "cargo::error=cannot install std to {}: {e}; set HD_HOME",
            dest.display()
        ),
    }
}

/// Installs the packaged programs into `$HD_HOME/stages/<digest>/`: their images, when
/// this builds for the machine that it runs on with `images`, or else their modules.
fn install_stages(home: &Path) -> Result<(), String> {
    let Some(packaged) = std::env::var_os("DEP_HD_PROGRAM_DIR").map(PathBuf::from) else {
        return Ok(());
    };
    let manifest = std::fs::read_to_string(packaged.join(STAGES_MANIFEST))
        .map_err(|_| format!("cannot read packaged {STAGES_MANIFEST}"))?;
    let digest = manifest
        .lines()
        .rev()
        .find_map(|l| l.strip_prefix("digest "))
        .filter(|h| h.len() == 32)
        .ok_or_else(|| format!("invalid packaged {STAGES_MANIFEST}"))?;
    let dest = home.join("stages").join(digest);
    // A deleted or edited tree reruns this script so `--force` restores it.
    println!("cargo::rerun-if-changed={}", dest.display());
    #[cfg(feature = "images")]
    let images = std::env::var_os("HOST") == std::env::var_os("TARGET");
    #[cfg(not(feature = "images"))]
    let images = false;
    if images {
        #[cfg(feature = "images")]
        {
            let version = env!("CARGO_PKG_VERSION");
            let jobs = std::env::var("NUM_JOBS")
                .ok()
                .and_then(|n| n.parse().ok())
                .unwrap_or(1);
            let programs =
                hd_program::Programs::open(&packaged, Some(version), "reinstall hd-lang")?;
            // A deleted image reruns this script, as a std file does.
            for file in programs.write_images(&dest, version, jobs)? {
                println!("cargo::rerun-if-changed={}", file.display());
            }
        }
    } else {
        let pairs = ["frames.wasm", "hd_native.wasm"].map(|f| (packaged.join(f), PathBuf::from(f)));
        place(&pairs, STAGES_MANIFEST, manifest.as_bytes(), &dest).map_err(|e| {
            format!(
                "cannot install stages to {}: {e}; set HD_HOME",
                dest.display()
            )
        })?;
    }
    println!("cargo::rustc-env=HD_INSTALLED_STAGES={}", dest.display());
    Ok(())
}

/// Builds the tree in a temporary sibling and renames it into place, so a
/// concurrent or interrupted build never leaves `dest` partial.
fn place(
    pairs: &[(PathBuf, PathBuf)],
    manifest_name: &str,
    manifest: &[u8],
    dest: &Path,
) -> std::io::Result<()> {
    // Whether `dest` holds the manifest and every file byte for byte.
    let same = || {
        std::fs::read(dest.join(manifest_name)).is_ok_and(|h| h == manifest)
            && pairs.iter().all(|(src, rel)| {
                std::fs::read(src)
                    .is_ok_and(|w| std::fs::read(dest.join(rel)).is_ok_and(|h| h == w))
            })
    };
    if same() {
        return Ok(());
    }
    let parent = dest.parent().unwrap_or(dest);
    std::fs::create_dir_all(parent)?;
    let (name, pid) = (
        dest.file_name().unwrap_or_default().to_string_lossy(),
        std::process::id(),
    );
    let temp = parent.join(format!(".{name}.{pid}.new"));
    // Only an interrupted build with this same process id left one.
    let _ = std::fs::remove_dir_all(&temp);
    std::fs::create_dir_all(&temp)?;
    for (src, rel) in pairs {
        let to = temp.join(rel);
        if let Some(dir) = to.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::copy(src, to)?;
    }
    std::fs::write(temp.join(manifest_name), manifest)?;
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
        Err(_) if same() => std::fs::remove_dir_all(&temp),
        Err(error) => Err(error),
    }
}

/// Every file under `root`, relative to it. cost: one listing per directory.
fn files(root: &Path) -> std::io::Result<Vec<PathBuf>> {
    let (mut out, mut pending) = (Vec::new(), vec![PathBuf::new()]);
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
