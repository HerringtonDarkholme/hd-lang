#![forbid(unsafe_code)]
//! `hd_program`: the files that an `hd` needs beside itself, and what names them.
//!
//! - The programs written in hd (`selfhost/`), as modules that the last release
//!   built (`scripts/build-stages.sh`): [`HD`], the command with the compiler in
//!   it, and [`FRAMES`], which a standalone executable has to name the frames of a
//!   panic. They are files (`lib/stages/`, `$HD_HOME/stages/`, `HD_STAGES`, or a
//!   checkout's `target/stages/`) that [`Programs`] verifies against
//!   `hd-stages.manifest`, so an edit of `selfhost/` rebuilds no Rust.
//! - Their images, machine code for this machine ([`write_images`]).
//! - std's folder and its identity ([`STD_HASH`], [`std_manifest`]).
//!
//! Prior art: rustc and Go build themselves with an earlier release of
//! themselves, and find rustc's sysroot and Go's `GOROOT` beside the binary. Both
//! put the hashes of those files in the keys of their caches, as `hd` does.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use hd_base::{Hash128, SliceSort as _, hash128};

pub mod std_manifest;

/// The text manifest listing each program's `.wasm` file and its xxh3-128 hash.
pub const MANIFEST: &str = "hd-stages.manifest";

/// The manifest's name in a std tree.
pub const STD_MANIFEST: &str = "hd-std.manifest";

/// The command with the compiler in it, for hd's own engine and the system's
/// memory (`selfhost/src/bin/hd_native.hd`). Its functions are in hd's low-level
/// IR, and not in Wasm.
pub const HD: &str = "hd_native";

/// What names the frames of a standalone executable's panic, which maps it only
/// then (`selfhost/src/bin/frames_stage.hd`).
pub const FRAMES: &str = "frames";

/// The programs of an installed `hd`.
pub const SHIPPED: [&str; 2] = [FRAMES, HD];

/// What names the Rust part of this `hd` among those that share a cache: a hash of
/// its sources and of its build's configuration (`build.rs`).
pub const COMPILER: &str = concat!("hd 0 ", env!("HD_BUILD_ID"));

include!(concat!(env!("OUT_DIR"), "/places.rs"));

/// The key of the image that the engine of key `engine` makes of the module
/// `program`, of digest `module`, and the image's file name in any folder.
///
/// cost: O(1) (hashes two 128-bit digests).
#[must_use]
pub fn image_key(program: &str, engine: Hash128, module: Hash128) -> (Hash128, String) {
    let mut key = hd_base::StableHasher::new("selfhost-given-stage-v1");
    key.hash(engine);
    key.hash(module);
    let key = key.finish();
    (key, format!("{program}-{:032x}.native", key.0))
}

/// Atomically writes `bytes` to `path` via a unique sibling file and rename.
pub fn publish(path: &Path, bytes: &[u8]) -> Result<(), String> {
    publish_inner(path, bytes, false)
}

/// Atomically writes executable `bytes` to `path` via a unique sibling file,
/// setting execute bits before rename while respecting the process `umask`.
pub fn publish_executable(path: &Path, bytes: &[u8]) -> Result<(), String> {
    publish_inner(path, bytes, true)
}

fn publish_inner(path: &Path, bytes: &[u8], executable: bool) -> Result<(), String> {
    use std::io::Write as _;
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let serial = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let temp = path.with_extension(format!("pending-{}-{nanos}-{serial}", std::process::id()));
    let res = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .and_then(|mut f| {
            f.write_all(bytes)?;
            if executable {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt as _;
                    // Derive execute bits from the kernel's umask-filtered read
                    // bits on the newly created file (0o666 & !umask -> add +x
                    // only where +r was permitted), avoiding a racy umask(2).
                    let mode = f.metadata()?.permissions().mode();
                    let exec_mode = mode | ((mode & 0o444) >> 2);
                    f.set_permissions(std::fs::Permissions::from_mode(exec_mode))?;
                }
            }
            Ok(())
        })
        .and_then(|()| std::fs::rename(&temp, path));
    if res.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    res.map_err(|e| format!("{}: {e}", path.display()))
}

/// Formats `hd-stages.manifest` for `version` and `entries` (sorted by name).
#[must_use]
pub fn format_manifest(version: &str, entries: &[(String, Hash128)]) -> String {
    let mut sorted = entries.to_vec();
    sorted.sort_stable_by(|a, b| a.0.cmp(&b.0));
    let mut body = format!("hd-stages 1\nversion {version}\n");
    for (name, hash) in &sorted {
        let _ = writeln!(body, "{name} {:032x}", hash.0);
    }
    let _ = writeln!(body, "digest {:032x}", hash128(body.as_bytes()).0);
    body
}

/// Parses and verifies `hd-stages.manifest`, returning `(version, sorted_files)`.
/// cost: O(manifest bytes).
fn parse_manifest(text: &str) -> Result<(String, Vec<(String, Hash128)>), String> {
    let mut lines = text.lines();
    if lines.next() != Some("hd-stages 1") {
        return Err("unknown stage manifest format".to_owned());
    }
    let version = lines
        .next()
        .and_then(|l| l.strip_prefix("version "))
        .ok_or("missing version line")?
        .to_owned();
    let (mut files, mut digest) = (Vec::new(), None);
    for line in lines {
        let (name, hex) = line
            .split_once(' ')
            .ok_or_else(|| format!("malformed line `{line}`"))?;
        let hash = (hex.len() == 32 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| u128::from_str_radix(hex, 16).ok().map(Hash128))
            .flatten()
            .ok_or_else(|| format!("invalid digest for `{name}`"))?;
        if name == "digest" {
            digest = Some(hash);
            break;
        }
        if name.is_empty()
            || name.contains(['/', '\\', '\0'])
            || matches!(name, "." | "..")
            || files.iter().any(|(seen, _)| seen == name)
        {
            return Err(format!("invalid stage entry `{name}`"));
        }
        files.push((name.to_owned(), hash));
    }
    let sum = digest.ok_or("missing digest line")?;
    let body = text
        .strip_suffix(&format!("digest {:032x}\n", sum.0))
        .ok_or("unexpected trailing bytes after digest")?;
    let found = hash128(body.as_bytes());
    if found != sum {
        return Err(format!(
            "manifest digest mismatch (expected {:032x}, found {:032x})",
            sum.0, found.0
        ));
    }
    files.sort_stable_by(|a, b| a.0.cmp(&b.0));
    Ok((version, files))
}

/// A folder of programs, which its `hd-stages.manifest` lists. Opening it checks the
/// manifest alone; each `.wasm` is verified when it is read.
#[derive(Clone, Debug)]
pub struct Programs {
    root: PathBuf,
    files: Vec<(String, Hash128)>,
    remedy: &'static str,
}

impl Programs {
    /// Opens `root`, verifying its manifest and version. cost: one manifest read.
    pub fn open(
        root: &Path,
        expected_version: Option<&str>,
        remedy: &'static str,
    ) -> Result<Programs, String> {
        if !root.is_dir() {
            return Err(format!(
                "stage directory {} is missing; {remedy}",
                root.display()
            ));
        }
        let path = root.join(MANIFEST);
        let text = std::fs::read_to_string(&path).map_err(|e| {
            format!(
                "cannot read stage manifest {}: {e}; {remedy}",
                path.display()
            )
        })?;
        let (version, files) = parse_manifest(&text)
            .map_err(|w| format!("invalid stage manifest {}: {w}; {remedy}", path.display()))?;
        let want = expected_version.unwrap_or(env!("CARGO_PKG_VERSION"));
        if version != want && (expected_version.is_some() || !version.is_empty()) {
            let found = if version.is_empty() {
                "a checkout build".into()
            } else {
                format!("hd {version}")
            };
            return Err(format!(
                "the stages in {} are from {found}, and this compiler is hd {want}; {remedy}",
                root.display()
            ));
        }
        Ok(Programs {
            root: root.to_owned(),
            files,
            remedy,
        })
    }

    /// The programs that a checkout's tests run: `HD_STAGES`, or
    /// [`DEV_PROGRAMS`].
    ///
    /// # Errors
    /// The folder or its manifest is missing or malformed.
    pub fn dev() -> Result<Programs, String> {
        let given = std::env::var_os("HD_STAGES").filter(|dir| !dir.is_empty());
        let dir = given
            .map(PathBuf::from)
            .or_else(|| DEV_PROGRAMS.map(PathBuf::from));
        let dir = dir.ok_or("no folder of a checkout's programs; set HD_STAGES")?;
        Programs::open(
            &dir,
            None,
            "in a checkout, run: bash scripts/build-stages.sh (or set HD_STAGES)",
        )
    }

    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    #[must_use]
    pub fn files(&self) -> &[(String, Hash128)] {
        &self.files
    }

    /// The digest that the manifest declares of `program`. cost: O(log N).
    ///
    /// # Errors
    /// The manifest does not list it.
    pub fn hash(&self, program: &str) -> Result<Hash128, String> {
        let name = format!("{program}.wasm");
        self.files
            .binary_search_by(|(file, _)| file.cmp(&name))
            .map(|at| self.files[at].1)
            .map_err(|_| {
                format!(
                    "stage `{program}` is not listed in {}; {}",
                    self.root.join(MANIFEST).display(),
                    self.remedy
                )
            })
    }

    /// The module of `program`, which is what the manifest says. cost: O(its
    /// bytes).
    ///
    /// # Errors
    /// It is missing, or another.
    pub fn read(&self, program: &str) -> Result<Vec<u8>, String> {
        let (expected, rem) = (self.hash(program)?, self.remedy);
        let path = self.root.join(format!("{program}.wasm"));
        let of = format!("stage `{program}` ({})", path.display());
        let bytes = std::fs::read(&path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                format!(
                    "{of} cannot be read: {e}; shipped releases omit `.wasm` stage modules, so set HD_STAGES to a directory containing them (such as a checkout's `target/stages` built by `bash scripts/build-stages.sh`)"
                )
            } else {
                format!("{of} cannot be read: {e}; {rem}")
            }
        })?;
        let found = hash128(&bytes);
        if found != expected {
            return Err(format!(
                "{of} does not match its manifest: expected digest {:032x}, found digest {:032x}; {rem}",
                expected.0, found.0
            ));
        }
        if !bytes.starts_with(b"\0asm") {
            return Err(format!("{of} is not a WebAssembly module; {rem}"));
        }
        Ok(bytes)
    }

    /// Writes the images of [`SHIPPED`] and a manifest of `version` to the folder
    /// `dir`, which is then that of an installed `hd`: no `.wasm` is there. Gives
    /// the images' files. One that is there whole stays. `jobs` threads compile.
    ///
    /// # Errors
    /// Why an image cannot be made or written.
    ///
    /// cost: a native compile of each module, about 20 CPU seconds for [`HD`].
    pub fn write_images(
        &self,
        dir: &Path,
        version: &str,
        jobs: usize,
    ) -> Result<Vec<PathBuf>, String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let engine = hd_host::stage_key(false)?;
        let (mut files, mut entries) = (Vec::new(), Vec::new());
        for program in SHIPPED {
            let hash = self.hash(program)?;
            entries.push((format!("{program}.wasm"), hash));
            let (key, file) = image_key(program, engine, hash);
            let path = dir.join(&file);
            if !hd_run::artifact::Native::open_key(&path).is_ok_and(|found| found == key) {
                let module = self.read(program)?;
                let native = if program == HD {
                    hd_host::precompile_program(&module, jobs, false)?
                } else {
                    hd_host::precompile_stage(&module, jobs, false)?
                };
                publish(&path, &hd_run::artifact::encode(native, &module, key)?)?;
            }
            files.push(path);
        }
        // The engine's own stage, which makes QBE's input.
        let (name, image) = hd_host::stage_image().map_err(|e| format!("{e:#}"))?;
        let path = dir.join(name);
        if !path.is_file() {
            publish(&path, &image)?;
        }
        files.push(path);
        let manifest = format_manifest(version, &entries);
        publish(&dir.join(MANIFEST), manifest.as_bytes())?;
        Ok(files)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder's manifest says its version and the digest of each program, and a
    /// program that is another is refused.
    #[test]
    fn a_folder_of_programs_is_what_its_manifest_says() {
        let root = std::env::temp_dir().join(format!("hd-programs-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let wasm = b"\0asm\x01\0\0\0";
        std::fs::write(root.join("frames.wasm"), wasm).unwrap();
        let entries = [("frames.wasm".to_owned(), hash128(wasm))];
        let text = format_manifest("0.0.1", &entries);
        let edited = parse_manifest(&text.replace("0.0.1", "0.0.2")).unwrap_err();
        assert!(edited.contains("digest mismatch"), "{edited}");
        std::fs::write(root.join(MANIFEST), &text).unwrap();
        let other = Programs::open(&root, Some("0.0.2"), "r").unwrap_err();
        assert!(other.contains("from hd 0.0.1"), "{other}");
        std::fs::write(root.join(MANIFEST), format_manifest("", &entries)).unwrap();
        let opened = Programs::open(&root, None, "r").unwrap();
        assert_eq!(opened.read(FRAMES).unwrap(), wasm);
        assert!(opened.hash(HD).unwrap_err().contains("is not listed"));
        std::fs::write(root.join("frames.wasm"), b"\0asm\x02\0\0\0").unwrap();
        let changed = opened.read(FRAMES).unwrap_err();
        assert!(changed.contains("does not match its manifest"), "{changed}");
        std::fs::remove_file(root.join("frames.wasm")).unwrap();
        let missing = opened.read(FRAMES).unwrap_err();
        assert!(missing.contains("HD_STAGES"), "{missing}");
        assert!(missing.contains("target/stages"), "{missing}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let plain = root.join("plain.bin");
            let exec = root.join("exec.bin");
            publish(&plain, b"abc").unwrap();
            publish_executable(&exec, b"abc").unwrap();
            let plain_mode = std::fs::metadata(&plain).unwrap().permissions().mode() & 0o777;
            let exec_mode = std::fs::metadata(&exec).unwrap().permissions().mode() & 0o777;
            assert_eq!(exec_mode, plain_mode | ((plain_mode & 0o444) >> 2));
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// `scripts/build-stages.sh --check` passes when `.inputs` matches the
    /// sources, builds nothing (no `stage0.sh` exists), and fails naming the
    /// stale stage after an edit of one of its sources.
    #[cfg(unix)]
    #[test]
    fn build_stages_check_reports_edited_source() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .expect("workspace root");
        let root =
            std::env::temp_dir().join(format!("hd-stages-check-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);

        std::fs::create_dir_all(root.join("selfhost/src")).unwrap();
        std::fs::create_dir_all(root.join("target/stages")).unwrap();
        let script = root.join("scripts/build-stages.sh");
        std::fs::create_dir_all(script.parent().expect("a folder")).unwrap();
        std::fs::copy(repo.join("scripts/build-stages.sh"), script).unwrap();
        std::fs::write(root.join("selfhost/STAGE0"), "0.0.16\n").unwrap();
        std::fs::write(root.join("selfhost/STAGES"), "driver: src/driver.hd\n").unwrap();
        std::fs::write(root.join("selfhost/src/driver.hd"), "one\n").unwrap();
        std::fs::write(root.join("target/stages/driver.wasm"), b"\0asm\x01\0\0\0").unwrap();
        std::fs::write(
            root.join("target/stages/driver.inputs"),
            "== STAGE0\n0.0.16\n== src/driver.hd\none\n",
        )
        .unwrap();
        std::fs::write(
            root.join("target/stages/hd-stages.manifest"),
            format_manifest(
                "",
                &[("driver.wasm".to_owned(), hash128(b"\0asm\x01\0\0\0"))],
            ),
        )
        .unwrap();

        // cost: two runs of the script, over one stage of one file.
        let check = || {
            std::process::Command::new("bash")
                .args(["scripts/build-stages.sh", "--check"])
                .current_dir(&root)
                .output()
                .expect("run build-stages.sh --check")
        };
        let ok = check();
        assert!(
            ok.status.success(),
            "{}",
            String::from_utf8_lossy(&ok.stderr)
        );
        std::fs::write(root.join("selfhost/src/driver.hd"), "two\n").unwrap();
        let stale = check();
        assert!(!stale.status.success());
        let stderr = String::from_utf8_lossy(&stale.stderr);
        assert!(stderr.contains("driver.wasm"), "{stderr}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
