//! Installs the std source tree `hd_driver` carries into `$HD_HOME/std/<hash>/`
//! (`HD_HOME` defaults to `~/.hd`) and records that path for `hd` as
//! `HD_INSTALLED_STD` (owner, 2026-12-01). `<hash>` is the manifest's std hash,
//! so versions sit side by side.
//!
//! `hd_driver` passes `DEP_HD_STD_*` from a published package's `std/` and
//! from a checkout's `lib/std` alike, so `cargo install hd-lang` and `cargo
//! install --path crates/hd-lang` both work.
//! Only a release build installs (`cargo install`'s default): the
//! workspace's debug builds and tests of this crate write nothing.
//!
//! A published package also installs the stage `.wasm` modules and
//! `hd-stages.manifest` into `$HD_HOME/stages/<digest>/`, and compiles the
//! images of the programs `hd_native` does not hold as machine code (`images`
//! feature, added by `published.toml`). Without them the first command compiles
//! those programs. This script then runs itself as `hd --serving-image`, which
//! compiles the program that serves host calls with the std it installed
//! (`hd_command/src/engine/served.rs`). A checkout build does not pass `DEP_HD_STAGES_DIR`, so
//! editing `selfhost/` never reruns this script.
//!
//! cost: one byte comparison of the F std files (B bytes, now 92 and 2.3 MB)
//! against an installed tree; on a difference one copy, O(F + B), and one
//! rename. A rebuild of the same std writes nothing. The images take 7
//! processor seconds, or a look at each when they are there.

#![allow(unexpected_cfgs, reason = "`published.toml` declares `images`")]

use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// The manifest's name in a std tree (`hd_project::deps::stdlib::MANIFEST`).
const MANIFEST: &str = "hd-std.manifest";
/// The manifest's name in a stages directory (`hd_stages::MANIFEST`).
const STAGES_MANIFEST: &str = "hd-stages.manifest";

fn main() -> ExitCode {
    // Cargo gives a build script no arguments: this is `hd`, which
    // `install_served` or a build of the program itself started.
    #[cfg(feature = "images")]
    if std::env::args_os().len() > 1 {
        return hd_command::main();
    }
    install();
    ExitCode::SUCCESS
}

fn install() {
    println!("cargo::rerun-if-env-changed=HD_HOME");
    println!("cargo::rerun-if-env-changed=HOME");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo::rustc-link-arg-bin=hd-runtime=-Wl,-headerpad,0x100");
        println!("cargo::rustc-link-arg-bin=hd-runtime-offline=-Wl,-headerpad,0x100");
    }
    // Workspace debug builds and tests write nothing to `~/.hd`. Published
    // packages carry `DEP_HD_STAGES_DIR` and install in every profile,
    // including `cargo install --debug`.
    let published = std::env::var_os("DEP_HD_STAGES_DIR").is_some();
    if !published && std::env::var("PROFILE").as_deref() != Ok("release") {
        return;
    }
    let dep = |key: &str| std::env::var_os(format!("DEP_HD_STD_{key}")).map(PathBuf::from);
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
    let stages = install_stages(&home).unwrap_or_else(|e| {
        println!("cargo::error={e}");
        None
    });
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
        Ok(()) => {
            println!("cargo::rustc-env=HD_INSTALLED_STD={}", dest.display());
            #[cfg(feature = "images")]
            if let Some(stages) = &stages {
                install_served(stages, &dest);
            }
            #[cfg(not(feature = "images"))]
            let _ = stages;
        }
        Err(e) => println!(
            "cargo::error=cannot install std to {}: {e}; set HD_HOME",
            dest.display()
        ),
    }
}

/// Adds the image of the program that serves host calls to `stages`, whose images
/// compile it, with the std in `std`. It has the key of the `hd` that this package
/// builds, since both are the same build of `hd_driver`. An `hd` that finds no
/// image of its key makes one, so a failure is no error.
#[cfg(feature = "images")]
fn install_served(stages: &Path, std: &Path) {
    // The script of another profile is another build, and may hold other stages.
    if std::env::var("PROFILE").as_deref() != Ok("release") {
        return;
    }
    let cache = PathBuf::from(std::env::var_os("OUT_DIR").unwrap_or_default()).join("served-cache");
    let made = std::env::current_exe().and_then(|hd| {
        std::process::Command::new(hd)
            .arg("--serving-image")
            .arg(stages)
            .env("HD_STD", std)
            .env("HD_STAGES", stages)
            .env("HD_CACHE", &cache)
            .output()
    });
    let _ = std::fs::remove_dir_all(&cache);
    let why = match made {
        Ok(made) if made.status.success() => return,
        Ok(made) => String::from_utf8_lossy(&made.stderr).replace('\n', " "),
        Err(error) => error.to_string(),
    };
    println!("cargo::warning=the first use of a socket in a test will compile a program: {why}");
}

/// Installs the packaged stage `.wasm` modules and `hd-stages.manifest` into
/// `$HD_HOME/stages/<digest>/`, and (when building for the host with `images`)
/// precompiles the `.native` images of programs `hd_native` does not hold as
/// machine code. Images are for this machine's kind, so cross-builds make none
/// and their `hd` makes them on first use. Gives the folder if it has images.
fn install_stages(home: &Path) -> Result<Option<PathBuf>, String> {
    let Some(primary) = std::env::var_os("DEP_HD_STAGES_DIR").map(PathBuf::from) else {
        return Ok(None);
    };
    let secondary = std::env::var_os("DEP_HD_STAGES_CODE_DIR").map(PathBuf::from);
    let manifest = std::fs::read_to_string(primary.join(STAGES_MANIFEST))
        .map_err(|_| format!("cannot read packaged {STAGES_MANIFEST}"))?;
    let digest = manifest
        .lines()
        .rev()
        .find_map(|l| l.strip_prefix("digest "))
        .filter(|h| h.len() == 32)
        .ok_or_else(|| format!("invalid packaged {STAGES_MANIFEST}"))?;
    let dest = home.join("stages").join(digest);
    // A deleted or edited stage tree reruns this script so `--force` restores it.
    println!("cargo::rerun-if-changed={}", dest.display());
    #[cfg(feature = "images")]
    let prebuild = std::env::var_os("HOST") == std::env::var_os("TARGET");
    #[cfg(not(feature = "images"))]
    let prebuild = false;
    if prebuild {
        // Native host install: ship only `hd-stages.manifest` and the prebuilt
        // `.native` images (no `.wasm` stage files). `hd_native/codegen/main.rs`
        // reports which stages it actually compiled for this target profile via
        // `DEP_HD_NATIVE_HELD` (so `--debug`, `OPT_LEVEL=0`, debug assertions,
        // and `HD_NATIVE_STAGES=0` never miss an image). `StageDir::open_split`
        // reads `opt.wasm` and `code.wasm` from `secondary` (`hd_stages_code`).
        place(&[], STAGES_MANIFEST, manifest.as_bytes(), &dest).map_err(|e| {
            format!(
                "cannot install stages to {}: {e}; set HD_HOME",
                dest.display()
            )
        })?;
        #[cfg(feature = "images")]
        {
            use hd_stages_native::{Program, StageDir};
            let jobs = std::env::var("NUM_JOBS")
                .ok()
                .and_then(|n| n.parse().ok())
                .unwrap_or(1);
            let held = parse_held(std::env::var("DEP_HD_NATIVE_HELD").ok().as_deref());
            let stages = StageDir::open_split(
                &primary,
                secondary.as_deref(),
                Some(env!("CARGO_PKG_VERSION")),
                "reinstall hd-lang",
            )?;
            let programs = Program::RUN.into_iter().filter(|&p| {
                !stages.hash(p).is_ok_and(|h| {
                    held.iter()
                        .any(|(name, digest)| name == p.name() && *digest == h.0)
                })
            });
            // A deleted image reruns this script, as a std file does.
            for file in hd_stages_native::write_images(&stages, &dest, programs, jobs)? {
                println!("cargo::rerun-if-changed={}", file.display());
            }
        }
    } else {
        let dirs = [Some(&primary), secondary.as_ref()];
        let pairs = manifest
            .lines()
            .skip(2)
            .filter_map(|l| l.split_once(' '))
            .take_while(|(n, _)| *n != "digest")
            .map(|(name, _)| {
                let src = dirs
                    .into_iter()
                    .flatten()
                    .map(|d| d.join(name))
                    .find(|p| p.is_file())
                    .ok_or_else(|| format!("packaged stage `{name}` is missing"))?;
                Ok((src, PathBuf::from(name)))
            })
            .collect::<Result<Vec<_>, String>>()?;
        place(&pairs, STAGES_MANIFEST, manifest.as_bytes(), &dest).map_err(|e| {
            format!(
                "cannot install stages to {}: {e}; set HD_HOME",
                dest.display()
            )
        })?;
    }
    println!("cargo::rustc-env=HD_INSTALLED_STAGES={}", dest.display());
    Ok(prebuild.then_some(dest))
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

/// Parses `DEP_HD_NATIVE_HELD` (`stage:hex32,...`) emitted by
/// `crates/hd_native/codegen/main.rs` for the target build profile.
#[cfg(feature = "images")]
fn parse_held(raw: Option<&str>) -> Vec<(String, u128)> {
    raw.unwrap_or("")
        .split(',')
        .filter_map(|entry| {
            let (name, hex) = entry.split_once(':')?;
            let digest = u128::from_str_radix(hex, 16).ok()?;
            Some((name.to_owned(), digest))
        })
        .collect()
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
