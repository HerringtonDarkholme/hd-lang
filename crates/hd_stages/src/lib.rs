//! The compiler's stages written in hd (`selfhost/`), as portable Wasm
//! modules that the last release built (`scripts/build-stages.sh`). Native
//! binaries and tests load them from files (`lib/stages/`, `$HD_HOME/stages/`,
//! `HD_STAGES`, or `target/stages/`) through [`StageDir`], verified against
//! `hd-stages.manifest`, so editing `selfhost/` rebuilds no Rust. Only
//! `hd_web` (`feature = "page"`) embeds its packed `page` stage.
//!
//! `hd_stages_native` runs them in process, as the shipped `hd` does.
//! [`node`] runs them in a Node process: `hd_command`'s builds without
//! `native` use it, and tests, by `hd_testkit`.
//!
//! Prior art: rustc and Go build themselves with an earlier release of
//! themselves; hd does so for the stages only, since Rust builds the rest.
//! Like rustc's sysroot and Go's `GOROOT` tool directory, hd resolves external
//! compiler artifacts beside the binary and hashes them into cache keys.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use hd_base::{Hash128, SliceSort as _, hash128};

pub mod columns;
#[cfg(feature = "node")]
pub mod durable;
pub mod host_abi;
#[cfg(feature = "node")]
pub mod node;
mod runner;
#[cfg(feature = "testing")]
pub mod testing;
mod texts;

// For its modules, which published `cargo install` builds install from `stages/`.
use hd_stages_code as _;

pub use runner::{Answering, COLUMNS, Front, StageRunner, UnitColumns, answering};
pub use texts::Texts;

/// The text manifest listing each stage `.wasm` file and its xxh3-128 hash.
pub const MANIFEST: &str = "hd-stages.manifest";

/// A program of the package that runs selected stages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Program {
    /// The parser, the resolver and the checker, an instance per run.
    Front,
    /// The optimizer's stage, an instance per thread that cleans bodies.
    Opt,
    /// The emitter and the linker, an instance per request of a link.
    Code,
    /// The unified driver and text-tool stage (`selfhost/src/bin/driver_stage.hd`):
    /// top-level compilation orchestration (`pkg.driver.run`), module discovery,
    /// diagnostics ordering/rendering, and source frame placement ([`Texts`]).
    Driver,
    /// The playground's combined stage module (`selfhost/src/bin/page_stage.hd`),
    /// embedded packed in `hd_web` and run natively by `hd_web`'s tests ([`testing::page`]).
    Page,
    /// The host bindings' generators, an instance per command that writes
    /// one. No stage of a build either.
    HostAbi,
    /// One command's use of the compile cache, an instance per command
    /// (`crates/hd_cache/src/packed.rs`).
    Cache,
    /// The engine of a durable run, an instance per run ([`durable`]). No
    /// stage of a build.
    Durable,
    /// The panic line-table formatter embedded into standalone executables and
    /// mapped lazily only on a panic (`selfhost/src/bin/frames_stage.hd`).
    Frames,
    /// The program that writes the ABI model's files, which only
    /// `hd_host_abi`'s test runs.
    AbiModel,
    /// The program that prints a body for the tests' `tir` and `own` views
    /// ([`testing`]).
    TirView,
    /// The runner of the stage cases, an instance per case ([`testing`]).
    Cases,
    /// The runner of the conformance suite, an instance per case
    /// ([`testing`]).
    Conformance,
    /// The program `hd`, which `hd` starts for the commands that it has. It
    /// is no stage: the ordinary runner runs it, with std's traits
    /// (`crates/hd_command/src/launcher.rs`). This one asks the stages to
    /// compile, and V8 runs it too ([`StageDir::command`]).
    Hd,
    /// The program `hd` with the compiler in itself, for hd's own engine and
    /// the system's memory. Its functions are in hd's low-level IR, and not in
    /// Wasm (`scripts/build-stages.sh`).
    HdNative,
}

impl Program {
    /// The programs that a command of a shipped `hd` may run: all but those for
    /// tests, and [`Program::Hd`].
    pub const RUN: [Program; 9] = [
        Program::Cache,
        Program::Code,
        Program::Durable,
        Program::Frames,
        Program::Front,
        Program::HdNative,
        Program::HostAbi,
        Program::Driver,
        Program::Opt,
    ];

    /// Those of [`Self::RUN`] that a shipped `hd` has as its own machine code
    /// (`hd_native`).
    pub const TRANSLATED: [Program; 5] = [
        Program::Cache,
        Program::Code,
        Program::Front,
        Program::HostAbi,
        Program::Opt,
    ];

    /// The key of the image that the engine of key `engine` makes of a module
    /// of digest `module_hash`, that of this program, and the image's file name
    /// in any folder that holds it.
    ///
    /// cost: O(1) (hashes two 128-bit digests).
    #[must_use]
    pub fn image_key(self, engine: Hash128, module_hash: Hash128) -> (Hash128, String) {
        let mut key = hd_base::StableHasher::new("selfhost-given-stage-v1");
        key.hash(engine);
        key.hash(module_hash);
        let key = key.finish();
        (key, format!("{}-{:032x}.native", self.name(), key.0))
    }

    /// Hash-named `.wasm` file name for an immutable copy on Node, so a stage
    /// replaced on disk after verification never runs under an old cache key.
    #[must_use]
    pub fn wasm_file(self, module_hash: Hash128) -> String {
        format!("{}-{:032x}.wasm", self.name(), module_hash.0)
    }

    /// The name in `selfhost/`: `src/bin/<name>_stage.hd`, or
    /// `src/bin/hd.hd` and `src/bin/hd_native.hd`.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Program::Front => "front",
            Program::Opt => "opt",
            Program::Code => "code",
            Program::Driver => "driver",
            Program::Page => "page",
            Program::HostAbi => "host_abi",
            Program::Cache => "cache",
            Program::Durable => "durable",
            Program::Frames => "frames",
            Program::AbiModel => "abi_model",
            Program::TirView => "tir_view",
            Program::Cases => "cases",
            Program::Conformance => "conformance",
            Program::Hd => "hd",
            Program::HdNative => "hd_native",
        }
    }

    #[must_use]
    pub fn file_name(self) -> String {
        format!("{}.wasm", self.name())
    }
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

/// Directory of stage `.wasm` files attested by `hd-stages.manifest`, with an
/// optional secondary directory for stages packaged in a sibling crate
/// (`hd_stages_code` holds `opt.wasm` and `code.wasm`).
/// Opening checks the manifest alone; each `.wasm` is verified when read.
#[derive(Clone, Debug)]
pub struct StageDir {
    root: PathBuf,
    secondary: Option<PathBuf>,
    files: Vec<(String, Hash128)>,
    remedy: &'static str,
}

impl StageDir {
    /// Opens `root`, verifying its manifest and version. cost: one manifest read.
    pub fn open(
        root: &Path,
        expected_version: Option<&str>,
        remedy: &'static str,
    ) -> Result<StageDir, String> {
        Self::open_in(root, None, expected_version, remedy)
    }

    /// Opens `primary` (holding `hd-stages.manifest`) with an optional
    /// `secondary` directory searched when a stage `.wasm` is not in `primary`.
    /// cost: one manifest read.
    pub fn open_split(
        primary: &Path,
        secondary: Option<&Path>,
        expected_version: Option<&str>,
        remedy: &'static str,
    ) -> Result<StageDir, String> {
        Self::open_in(primary, secondary, expected_version, remedy)
    }

    fn open_in(
        root: &Path,
        secondary: Option<&Path>,
        expected_version: Option<&str>,
        remedy: &'static str,
    ) -> Result<StageDir, String> {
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
        Ok(StageDir {
            root: root.to_owned(),
            secondary: secondary.map(Path::to_owned),
            files,
            remedy,
        })
    }

    /// Checkout / test stage directory: `HD_STAGES`, else `DEV_STAGES_DIR`.
    pub fn dev() -> Result<&'static StageDir, String> {
        static DEV: OnceLock<Result<StageDir, String>> = OnceLock::new();
        DEV.get_or_init(|| {
            let dir = std::env::var_os("HD_STAGES")
                .filter(|d| !d.is_empty())
                .map(PathBuf::from)
                .or_else(|| DEV_STAGES_DIR.map(PathBuf::from))
                .ok_or("no checkout stage directory; set HD_STAGES or run `bash scripts/build-stages.sh`")?;
            StageDir::open(&dir, None, "in a checkout, run: bash scripts/build-stages.sh (or set HD_STAGES)")
        })
        .as_ref()
        .map_err(Clone::clone)
    }

    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    #[must_use]
    pub fn files(&self) -> &[(String, Hash128)] {
        &self.files
    }

    /// Declared xxh3-128 digest of `program` in this manifest. cost: O(log N).
    pub fn hash(&self, program: Program) -> Result<Hash128, String> {
        let name = program.file_name();
        self.files
            .binary_search_by(|(file, _)| file.cmp(&name))
            .map(|at| self.files[at].1)
            .map_err(|_| {
                format!(
                    "stage `{}` is not listed in {}; {}",
                    program.name(),
                    self.root.join(MANIFEST).display(),
                    self.remedy
                )
            })
    }

    /// The program `hd` that hd's own engine runs: the one with the compiler
    /// in itself, or [`Program::Hd`] where this folder lists no other. The
    /// published crates have room for that one alone while they hold the
    /// stages too (`tools/src/publish_crates.hd`, `STAGED`).
    /// cost: O(log N).
    #[must_use]
    pub fn command(&self) -> Program {
        match self.hash(Program::HdNative) {
            Ok(_) => Program::HdNative,
            Err(_) => Program::Hd,
        }
    }

    /// [`Program::RUN`], with the program `hd` of this folder.
    #[must_use]
    pub fn run(&self) -> [Program; 9] {
        Program::RUN.map(|program| match program {
            Program::HdNative => self.command(),
            other => other,
        })
    }

    #[must_use]
    pub fn path(&self, program: Program) -> PathBuf {
        let name = program.file_name();
        let primary = self.root.join(&name);
        if !primary.is_file()
            && let Some(sec) = &self.secondary
        {
            let alt = sec.join(&name);
            if alt.is_file() {
                return alt;
            }
        }
        primary
    }

    /// Reads `program`'s `.wasm` and verifies its manifest digest and header. cost: O(file bytes).
    pub fn read(&self, program: Program) -> Result<Vec<u8>, String> {
        let (expected, path) = (self.hash(program)?, self.path(program));
        let (name, rem) = (program.name(), self.remedy);
        let bytes = std::fs::read(&path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                format!(
                    "stage `{name}` ({}) cannot be read: {e}; shipped releases omit `.wasm` stage modules, so set HD_STAGES to a directory containing them (such as a checkout's `target/stages` built by `bash scripts/build-stages.sh`)",
                    path.display()
                )
            } else {
                format!(
                    "stage `{name}` ({}) cannot be read: {e}; {rem}",
                    path.display()
                )
            }
        })?;
        let found = hash128(&bytes);
        if found != expected {
            return Err(format!(
                "stage `{name}` ({}) does not match its manifest: expected digest {:032x}, found digest {:032x}; {rem}",
                path.display(),
                expected.0,
                found.0
            ));
        }
        if !bytes.starts_with(b"\0asm") {
            return Err(format!(
                "stage `{name}` ({}) is not a WebAssembly module; {rem}",
                path.display()
            ));
        }
        Ok(bytes)
    }

    /// Writes a versioned `hd-stages.manifest` for `programs` into `dest`
    /// without copying `.wasm` files (for shipped native installations whose
    /// stages run from `hd_native` or prebuilt `.native` images).
    pub fn write_manifest(
        &self,
        dest: &Path,
        programs: &[Program],
        version: &str,
    ) -> Result<(), String> {
        std::fs::create_dir_all(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
        let mut entries = Vec::with_capacity(programs.len());
        for &program in programs {
            entries.push((program.file_name(), self.hash(program)?));
        }
        publish(
            &dest.join(MANIFEST),
            format_manifest(version, &entries).as_bytes(),
        )
    }

    /// Copies `programs` into `dest` atomically, writing `hd-stages.manifest` last.
    pub fn copy_to(&self, dest: &Path, programs: &[Program], version: &str) -> Result<(), String> {
        std::fs::create_dir_all(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
        let mut entries = Vec::with_capacity(programs.len());
        for &program in programs {
            let (expected, name) = (self.hash(program)?, program.file_name());
            if !std::fs::read(dest.join(&name)).is_ok_and(|have| hash128(&have) == expected) {
                publish(&dest.join(&name), &self.read(program)?)?;
            }
            entries.push((name, expected));
        }
        publish(
            &dest.join(MANIFEST),
            format_manifest(version, &entries).as_bytes(),
        )
    }
}

include!(concat!(env!("OUT_DIR"), "/stages.rs"));

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_and_stage_dir_checks() {
        let dir = StageDir::dev().expect("checkout stages");
        for program in Program::RUN {
            assert!(dir.read(program).expect("stage").starts_with(b"\0asm"));
        }
        let root = std::env::temp_dir().join(format!("hd-stage-dir-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let wasm = b"\0asm\x01\0\0\0";
        std::fs::write(root.join("front.wasm"), wasm).unwrap();
        let entries = [("front.wasm".to_owned(), hash128(wasm))];
        let text = format_manifest("0.0.1", &entries);
        assert!(
            parse_manifest(&text.replace("0.0.1", "0.0.2"))
                .unwrap_err()
                .contains("digest mismatch")
        );
        std::fs::write(root.join(MANIFEST), &text).unwrap();
        assert!(
            StageDir::open(&root, Some("0.0.2"), "r")
                .unwrap_err()
                .contains("from hd 0.0.1")
        );
        std::fs::write(root.join(MANIFEST), format_manifest("", &entries)).unwrap();
        let opened = StageDir::open(&root, None, "r").unwrap();
        assert_eq!(opened.read(Program::Front).unwrap(), wasm);
        let manifest_only = root.join("manifest-only");
        opened
            .write_manifest(&manifest_only, &[Program::Front], "0.0.1")
            .unwrap();
        let shipped = StageDir::open(&manifest_only, Some("0.0.1"), "r").unwrap();
        assert_eq!(shipped.hash(Program::Front).unwrap(), hash128(wasm));
        assert!(!manifest_only.join("front.wasm").exists());
        let missing = shipped.read(Program::Front).unwrap_err();
        assert!(missing.contains("HD_STAGES"), "{missing}");
        assert!(missing.contains("target/stages"), "{missing}");
        // Split stage directories read `.wasm` modules from `secondary` when absent from `primary`.
        let split_primary = root.join("split-primary");
        let split_secondary = root.join("split-secondary");
        std::fs::create_dir_all(&split_primary).unwrap();
        std::fs::create_dir_all(&split_secondary).unwrap();
        let opt_wasm = b"\0asm\x01\0\0\0\x00";
        std::fs::write(split_primary.join("front.wasm"), wasm).unwrap();
        std::fs::write(split_secondary.join("opt.wasm"), opt_wasm).unwrap();
        let split_manifest = format_manifest(
            "0.0.1",
            &[
                ("front.wasm".to_owned(), hash128(wasm)),
                ("opt.wasm".to_owned(), hash128(opt_wasm)),
            ],
        );
        std::fs::write(split_primary.join(MANIFEST), split_manifest).unwrap();
        let split =
            StageDir::open_split(&split_primary, Some(&split_secondary), Some("0.0.1"), "r")
                .unwrap();
        assert_eq!(split.read(Program::Front).unwrap(), wasm);
        assert_eq!(split.read(Program::Opt).unwrap(), opt_wasm);
        std::fs::write(root.join("front.wasm"), b"\0asm\x02\0\0\0").unwrap();
        assert!(
            opened
                .read(Program::Front)
                .unwrap_err()
                .contains("does not match its manifest")
        );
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
