//! Installs std sources (`$HD_HOME/std/<hash>/`) and, for published
//! `cargo install hd-lang`, stage modules + images (`$HD_HOME/stages/<hash>/`).

#![allow(unexpected_cfgs, reason = "`published.toml` declares `images`")]

use std::path::{Path, PathBuf};

const MANIFEST: &str = "hd-std.manifest";
const STAGES_MANIFEST: &str = "hd-stages.manifest";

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

fn install_stages(home: &Path) -> Result<(), String> {
    let Some(primary) = std::env::var_os("DEP_HD_STAGES_DIR").map(PathBuf::from) else {
        return Ok(());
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
    let dest = home.join("stages").join(digest);
    println!("cargo::rerun-if-changed={}", dest.display());
    place(&pairs, STAGES_MANIFEST, manifest.as_bytes(), &dest).map_err(|e| {
        format!(
            "cannot install stages to {}: {e}; set HD_HOME",
            dest.display()
        )
    })?;
    #[cfg(feature = "images")]
    if std::env::var_os("HOST") == std::env::var_os("TARGET") {
        use hd_stages_wasmtime::{Program, StageDir};
        let jobs = std::env::var("NUM_JOBS")
            .ok()
            .and_then(|n| n.parse().ok())
            .unwrap_or(1);
        let programs = Program::RUN
            .into_iter()
            .filter(|p| !Program::TRANSLATED.contains(p));
        let stages = StageDir::open(&dest, Some(env!("CARGO_PKG_VERSION")), "reinstall hd-lang")?;
        for file in hd_stages_wasmtime::write_images(&stages, &dest, programs, jobs)? {
            println!("cargo::rerun-if-changed={}", file.display());
        }
    }
    println!("cargo::rustc-env=HD_INSTALLED_STAGES={}", dest.display());
    Ok(())
}

fn place(
    pairs: &[(PathBuf, PathBuf)],
    manifest_name: &str,
    manifest: &[u8],
    dest: &Path,
) -> std::io::Result<()> {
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
    let stale = parent.join(format!(".{name}.{pid}.old"));
    let moved = std::fs::rename(dest, &stale).is_ok();
    let placed = std::fs::rename(&temp, dest);
    if moved {
        let _ = std::fs::remove_dir_all(&stale);
    }
    match placed {
        Ok(()) => Ok(()),
        Err(_) if same() => std::fs::remove_dir_all(&temp),
        Err(error) => Err(error),
    }
}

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
