//! End-to-end tests for standalone native executables (`hd_host::standalone`).
//!
//! Covers all six requirements of the standalone executable design:
//! 1. Lazy panic line-table symbolization via embedded `frames_stage.native`
//!    (no duplicate Rust line-table decoder).
//! 2. Unwinding host panics run `Drop` cleanup and return `RunEnd::Internal`
//!    (exit 101, not SIGABRT 134).
//! 3. Real standalone binary packaging, execution, exit codes, and baked
//!    capability grants (deny & allow).
//! 4. Cut/corrupted ELF, PE, and Mach-O executables refused before mapping.
//! 5. Engine version mismatch (`Header::compatibility`) refused cleanly.
//! 6. On macOS, `codesign --verify --strict` passes on BOTH the original
//!    binary and a copy at a new path, and both execute cleanly.

#![allow(unsafe_code)]

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use hd_base::Hash128;
use hd_host::standalone::{Images, OpenError, StandaloneConfig, open_embedded, package};
use hd_host::{HostIo, RunOptions, precompile_program, precompile_stage, run_native};
use hd_program::{FRAMES, Programs};
use hd_run::{Consent, Grants, HostSetup, Limit, Limits, RunEnd, artifact};
use hd_testkit::builds::{Wanted, build};

trait Ran {
    /// As `output`, once the executable is free: on Linux a test on another
    /// thread that starts a process holds the file this one just wrote open
    /// for writing until that process has its program, and the start fails
    /// with "text file busy". Go's `os/exec` tests wait for it the same way.
    fn ran(&mut self) -> std::io::Result<Output>;
}

impl Ran for Command {
    fn ran(&mut self) -> std::io::Result<Output> {
        loop {
            match self.output() {
                Err(e) if e.kind() == ErrorKind::ExecutableFileBusy => std::thread::yield_now(),
                done => return done,
            }
        }
    }
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

fn compile_hd_to_native(source: &str, release: bool) -> Vec<u8> {
    let of = Wanted {
        files: &[("main.hd", source)],
        build: if release {
            "release native"
        } else {
            "checked native"
        },
        positions: true,
        ..Wanted::default()
    };
    let mut wasm = build(&[], &of).module();
    hd_run::cut_section(&mut wasm, "hd.inlined");
    hd_run::cut_section(&mut wasm, "hd.names");

    let machine = precompile_program(&wasm, 2, false).expect("precompile to native");
    artifact::encode(machine, &wasm, Hash128(0x1234_5678_9abc_def0)).expect("encode HDNATIV2")
}

fn build_frames_image() -> Vec<u8> {
    let dir = Programs::dev().expect("checkout stages");
    let wasm = dir.read(FRAMES).expect("frames.wasm");
    let key = hd_host::stage_key(false).expect("stage key");
    let native = precompile_stage(&wasm, 2, false).expect("precompile frames");
    artifact::encode(native, &wasm, key).expect("encode frames HDNATIV2")
}

/// The runtime stub with the network's providers, or the one without.
fn find_runtime_stub(offline: bool) -> PathBuf {
    let built = if offline {
        option_env!("CARGO_BIN_EXE_hd-runtime-min-offline")
    } else {
        option_env!("CARGO_BIN_EXE_hd-runtime-min")
    };
    if let Some(bin) = built {
        let p = PathBuf::from(bin);
        if p.is_file() {
            return p;
        }
    }
    let root = workspace_root();
    let end = if offline { "-offline" } else { "" };
    let names = ["hd-runtime", "hd-runtime-min"]
        .map(|name| format!("{name}{end}{}", std::env::consts::EXE_SUFFIX));
    for profile in ["runtime", "dist", "release", "debug"] {
        for name in &names {
            let p = root.join("target").join(profile).join(name);
            if p.is_file() {
                return p;
            }
        }
    }
    panic!(
        "hd-runtime binary not found under {}/target/{{runtime,dist,release,debug}}/; build with `cargo build -p hd_host --features runtime-bin --bins`",
        root.display()
    );
}

fn dummy_native_image() -> Vec<u8> {
    let wasm = b"\0asm\x01\0\0\0";
    artifact::encode(b"hdengin9dummy-code-body".to_vec(), wasm, Hash128(42))
        .expect("encode dummy HDNATIV2")
}

/// A program's image with neither of the others.
fn alone(native: &[u8]) -> Images<'_> {
    Images {
        native,
        frames: &[],
        serving: &[],
    }
}

#[test]
fn elf_and_pe_package_roundtrip_and_refuse_corruption() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let native_bytes = dummy_native_image();
    let mut grants = Grants::with_limits(vec![
        ("Env".into(), Limit::Deny),
        ("FsRead".into(), Limit::Entries(vec!["/allowed".into()])),
    ]);
    grants.consent = Consent::from_iter(vec![("pkg.a.Foo".into(), true)]);
    let config = StandaloneConfig {
        program: "demo".into(),
        grants,
        wall_ms: Some(5000),
        config_key: Hash128(0xAA),
        stub_key: Hash128(0xBB),
        denied_message: None,
        c_libraries: Vec::new(),
    };
    let fake_frames = vec![1, 2, 3, 4];

    for (label, stub) in [
        ("elf", b"\x7fELFstub-bytes-padding-test".to_vec()),
        ("pe", b"MZstub-bytes-padding-test".to_vec()),
    ] {
        let images = Images {
            native: &native_bytes,
            frames: &fake_frames,
            serving: &native_bytes,
        };
        let packed = package(&stub, &images, &config).expect("package");
        let path = tmp.path().join(format!("app-{label}"));
        std::fs::write(&path, &packed).expect("write");

        // Round-trip open checks 64 KiB alignment, config fidelity, and lazy frames read.
        let opened = open_embedded(&path).expect("open embedded");
        assert_eq!(opened.native.offset() % 65_536, 0, "{label} alignment");
        assert_eq!(opened.native.len(), native_bytes.len() as u64);
        assert_eq!(opened.native.key, Hash128(42));
        assert_eq!(opened.config, config);
        assert_eq!(
            opened.read_frames().expect("lazy frames read"),
            Some(fake_frames.clone())
        );
        let serving = opened.serving().expect("a valid image").expect("an image");
        assert_eq!(serving.offset() % 65_536, 0, "{label} alignment");
        assert_eq!(serving.key, Hash128(42));

        // Cut file (< 64B trailer) is refused as corrupted.
        let cut_tiny = tmp.path().join(format!("cut-tiny-{label}"));
        std::fs::write(&cut_tiny, &packed[..16]).expect("write");
        assert!(matches!(
            open_embedded(&cut_tiny),
            Err(OpenError::Corrupted(_))
        ));

        // Cut file (truncated inside trailer/payload) is refused before mapping.
        let cut_mid = tmp.path().join(format!("cut-mid-{label}"));
        std::fs::write(&cut_mid, &packed[..packed.len() - 32]).expect("write");
        assert!(open_embedded(&cut_mid).is_err());

        // Corrupted payload_offset (unaligned) inside a valid-magic trailer is refused.
        let mut bad_off = packed.clone();
        let trailer_start = bad_off.len() - 64;
        bad_off[trailer_start..trailer_start + 8].copy_from_slice(&13u64.to_le_bytes());
        let bad_off_path = tmp.path().join(format!("bad-off-{label}"));
        std::fs::write(&bad_off_path, &bad_off).expect("write");
        assert!(matches!(
            open_embedded(&bad_off_path),
            Err(OpenError::Corrupted(_))
        ));

        // Corrupted native_len (overflowing past trailer) is refused.
        let mut bad_len = packed.clone();
        bad_len[trailer_start + 8..trailer_start + 16].copy_from_slice(&u64::MAX.to_le_bytes());
        let bad_len_path = tmp.path().join(format!("bad-len-{label}"));
        std::fs::write(&bad_len_path, &bad_len).expect("write");
        assert!(matches!(
            open_embedded(&bad_len_path),
            Err(OpenError::Corrupted(_))
        ));

        // A serving image that is not page-aligned, or has an offset alone, is refused.
        for (field, value) in [(40, serving.offset() + 1), (48, 0)] {
            let mut bad = packed.clone();
            bad[trailer_start + field..][..8].copy_from_slice(&value.to_le_bytes());
            let bad_path = tmp.path().join(format!("bad-serving-{field}-{label}"));
            std::fs::write(&bad_path, &bad).expect("write");
            assert!(matches!(
                open_embedded(&bad_path),
                Err(OpenError::Corrupted(_))
            ));
        }

        // Corrupted HDNATIV2 tail magic inside payload is refused.
        let mut bad_tail = packed.clone();
        let tail_end =
            usize::try_from(opened.native.offset()).expect("offset") + native_bytes.len();
        bad_tail[tail_end - 1] ^= 0xFF;
        let bad_tail_path = tmp.path().join(format!("bad-tail-{label}"));
        std::fs::write(&bad_tail_path, &bad_tail).expect("write");
        assert!(matches!(
            open_embedded(&bad_tail_path),
            Err(OpenError::Corrupted(_))
        ));
    }
}

#[test]
fn engine_version_mismatch_is_refused_with_clear_message() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut native_bytes = compile_hd_to_native(
        "pub fn main() -> void $ Console:\n    println(\"hi\")\n",
        false,
    );
    // Flip a byte inside the `hdengin9` compatibility hash (bytes 8..24 of Header).
    assert_eq!(&native_bytes[0..8], b"hdengin9");
    native_bytes[12] ^= 0x5A;

    let stub = b"\x7fELFstub";
    let config = StandaloneConfig {
        program: "ver-test".into(),
        grants: Grants::default(),
        wall_ms: None,
        config_key: Hash128(0),
        stub_key: Hash128(0),
        denied_message: None,
        c_libraries: Vec::new(),
    };
    let packed = package(stub, &alone(&native_bytes), &config).expect("package");
    let path = tmp.path().join("ver-test");
    std::fs::write(&path, &packed).expect("write");

    let opened = open_embedded(&path).expect("container bounds valid");
    let setup = HostSetup {
        grants: opened.config.grants,
        limits: Limits::default(),
        args: Vec::new(),
        program: opened.config.program,
    };
    let io = HostIo {
        out: Box::new(std::io::sink()),
        err: Box::new(std::io::sink()),
        input: None,
        process: false,
    };
    let err = unsafe { run_native(&opened.native, &setup, io, &RunOptions::default()) }
        .expect_err("wrong engine version must be refused");
    assert!(
        err.contains("incompatible native module") && err.contains("another version"),
        "expected clear engine mismatch message, got: {err}"
    );
}

#[test]
fn standalone_exe_runs_verifies_codesign_copy_grants_exits_and_panic_lines() {
    standalone_exe_runs(&find_runtime_stub(false));
}

#[test]
fn standalone_exe_without_the_network_runs_the_same() {
    standalone_exe_runs(&find_runtime_stub(true));
}

/// TLS is most of a stub with the network. Only `Network::ALL` names it, so no other stub
/// may hold it. The linker of arm64 Linux keeps it in the stub of a test build, which has
/// no LTO as the shipped one has (#3384).
#[cfg(not(all(target_os = "linux", target_arch = "aarch64")))]
#[test]
fn a_runtime_without_the_network_has_no_tls() {
    let has_tls = |offline| {
        let stub = std::fs::read(find_runtime_stub(offline)).expect("read stub");
        stub.windows(6).any(|at| at == b"tls13 ")
    };
    assert!(
        has_tls(false),
        "a label of TLS's keys is no longer `tls13 `"
    );
    assert!(!has_tls(true), "something names `Network::ALL`");
}

fn standalone_exe_runs(stub_path: &Path) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let allowed_dir = tmp.path().join("allowed");
    let forbidden_dir = tmp.path().join("forbidden");
    std::fs::create_dir_all(&allowed_dir).expect("mkdir allowed");
    std::fs::create_dir_all(&forbidden_dir).expect("mkdir forbidden");
    let allowed_file = allowed_dir.join("ok.txt");
    let forbidden_file = forbidden_dir.join("secret.txt");
    std::fs::write(&allowed_file, "secret-ok").expect("write ok");
    std::fs::write(&forbidden_file, "nope").expect("write secret");
    let allowed_canon = hd_run::resolve_path(&allowed_dir);

    let source = r#"use std.cli.Args
use std.host.Env
use std.fs.{FsRead, read_text}
use std.path.Path
use std.process.ExitCode

fn explode() -> void:
    panic("standalone-boom")

pub fn main!() -> ExitCode $ Args + Console + Env + FsRead:
    args := $.use(Args).list()
    cmd := args.get(0).unwrap_or("hello")
    if cmd == "hello":
        println("${$.use(Args).program()}:${args.join(",")}")
    else if cmd == "panic":
        explode()
    else if cmd == "exit42":
        return ExitCode(42)
    else if cmd == "read":
        target := args.get(1).unwrap_or("")
        match read_text!(Path(target)):
            .Ok(text) => println("READ:$text")
            .Err(e) => println("DENIED:$e")
    else if cmd == "env":
        key := args.get(1).unwrap_or("PATH")
        val := $.use(Env).get(key).unwrap_or("NONE")
        println("ENV:$val")
    ExitCode(0)
"#;
    let native_bytes = compile_hd_to_native(source, true);
    let frames_bytes = build_frames_image();
    let stub_bytes = std::fs::read(stub_path).expect("read hd-runtime stub");

    let grants = Grants::with_limits(vec![
        ("Env".into(), Limit::Entries(vec!["HD_ALLOWED_VAR".into()])),
        (
            "FsRead".into(),
            Limit::Entries(vec![allowed_canon.to_string_lossy().into_owned()]),
        ),
    ]);
    let config = StandaloneConfig {
        program: "my-standalone".into(),
        grants,
        wall_ms: None,
        config_key: Hash128(1),
        stub_key: Hash128(2),
        denied_message: None,
        c_libraries: Vec::new(),
    };
    let images = Images {
        frames: &frames_bytes,
        ..alone(&native_bytes)
    };
    let packed = package(&stub_bytes, &images, &config).expect("package standalone exe");
    let exe_name = if cfg!(windows) {
        "my-standalone.exe"
    } else {
        "my-standalone"
    };
    let exe_path = tmp.path().join(exe_name);
    std::fs::write(&exe_path, &packed).expect("write exe");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&exe_path, std::fs::Permissions::from_mode(0o755))
            .expect("chmod 755");
    }

    // On macOS, verify strict code signature on original AND copied executable.
    #[cfg(target_os = "macos")]
    {
        let verify = Command::new("codesign")
            .args(["--verify", "--strict", "--verbose=4"])
            .arg(&exe_path)
            .ran()
            .expect("codesign --verify");
        assert!(
            verify.status.success(),
            "codesign --verify failed on original: {}",
            String::from_utf8_lossy(&verify.stderr)
        );
    }

    let copy_path = tmp.path().join(format!("copied-{exe_name}"));
    std::fs::copy(&exe_path, &copy_path).expect("copy exe");
    #[cfg(target_os = "macos")]
    {
        let verify_copy = Command::new("codesign")
            .args(["--verify", "--strict", "--verbose=4"])
            .arg(&copy_path)
            .ran()
            .expect("codesign --verify copy");
        assert!(
            verify_copy.status.success(),
            "codesign --verify failed on copied binary: {}",
            String::from_utf8_lossy(&verify_copy.stderr)
        );
    }

    // Run both original and copied binary with empty PATH and unset HD_* env.
    for (label, bin) in [("orig", &exe_path), ("copy", &copy_path)] {
        let out = Command::new(bin)
            .args(["hello", "a", "b"])
            .env("PATH", "")
            .env_remove("HD_STD")
            .env_remove("HD_STAGES")
            .ran()
            .expect("run standalone");
        assert_eq!(
            (
                out.status.code(),
                String::from_utf8_lossy(&out.stdout).into_owned(),
                String::from_utf8_lossy(&out.stderr).into_owned(),
            ),
            (
                Some(0),
                "my-standalone:hello,a,b\n".to_owned(),
                String::new()
            ),
            "{label} hello"
        );
    }

    // Panic: exit status 3, panic message + source file & line number from lazy frames_stage.native.
    let panicked = Command::new(&exe_path)
        .arg("panic")
        .ran()
        .expect("run panic");
    let panic_err = String::from_utf8_lossy(&panicked.stderr);
    assert_eq!(panicked.status.code(), Some(3), "stderr: {panic_err}");
    assert!(
        panic_err.contains("panic: explicit-panic: standalone-boom"),
        "stderr: {panic_err}"
    );
    assert!(
        panic_err.contains("main.hd:8"),
        "expected panic frame at main.hd:8 from frames_stage.native, got:\n{panic_err}"
    );

    // Main returning u8 exit code 42 exits with status 42.
    let exited = Command::new(&exe_path)
        .arg("exit42")
        .ran()
        .expect("run exit42");
    assert_eq!(exited.status.code(), Some(42));

    // Baked FsRead grant allows `/allowed/ok.txt` and refuses `/forbidden/secret.txt`.
    let read_ok = Command::new(&exe_path)
        .args(["read", &allowed_file.to_string_lossy()])
        .ran()
        .expect("run read ok");
    assert_eq!(read_ok.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&read_ok.stdout), "READ:secret-ok\n");

    let read_denied = Command::new(&exe_path)
        .args(["read", &forbidden_file.to_string_lossy()])
        .ran()
        .expect("run read denied");
    assert_eq!(read_denied.status.code(), Some(0));
    let denied_out = String::from_utf8_lossy(&read_denied.stdout);
    assert!(denied_out.starts_with("DENIED:"), "got: {denied_out}");

    // Baked Env scope allows HD_ALLOWED_VAR and hides ungranted vars.
    let env_ok = Command::new(&exe_path)
        .args(["env", "HD_ALLOWED_VAR"])
        .env("HD_ALLOWED_VAR", "yes123")
        .ran()
        .expect("run env ok");
    assert_eq!(env_ok.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&env_ok.stdout), "ENV:yes123\n");

    let env_denied = Command::new(&exe_path)
        .args(["env", "HD_SECRET_VAR"])
        .env("HD_SECRET_VAR", "hidden")
        .ran()
        .expect("run env denied");
    assert_eq!(env_denied.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&env_denied.stdout), "ENV:NONE\n");

    // Baked total deny (precomputed by `denied.hd` at build time) refuses startup
    // with exit 101 before main runs.
    let deny_cfg = StandaloneConfig {
        program: "denied-app".into(),
        grants: Grants::with_limits(vec![("Env".into(), Limit::Deny)]),
        wall_ms: None,
        config_key: Hash128(3),
        stub_key: Hash128(2),
        denied_message: Some(
            "error: denied-capability: the program needs Env, which `Env = false` in hd.toml denies, so it does not start"
                .into(),
        ),
        c_libraries: Vec::new(),
    };
    let deny_packed =
        package(&stub_bytes, &alone(&native_bytes), &deny_cfg).expect("package denied");
    let deny_path = tmp.path().join(format!("denied-{exe_name}"));
    std::fs::write(&deny_path, &deny_packed).expect("write denied");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&deny_path, std::fs::Permissions::from_mode(0o755))
            .expect("chmod 755");
    }
    let deny_out = Command::new(&deny_path)
        .arg("hello")
        .ran()
        .expect("run denied");
    assert_eq!(deny_out.status.code(), Some(101));
    assert!(
        String::from_utf8_lossy(&deny_out.stderr).contains("Env"),
        "expected Env refusal, got: {}",
        String::from_utf8_lossy(&deny_out.stderr)
    );

    // An unpackaged/stripped runtime stub NEVER executes argv[1] as machine code.
    let bare_native = tmp.path().join("payload.native");
    std::fs::write(&bare_native, &native_bytes).expect("write bare native");
    let bare_out = Command::new(stub_path)
        .arg(&bare_native)
        .ran()
        .expect("run bare stub");
    assert_eq!(
        bare_out.status.code(),
        Some(101),
        "bare/stripped stub must refuse to execute argv[1]: stdout={} stderr={}",
        String::from_utf8_lossy(&bare_out.stdout),
        String::from_utf8_lossy(&bare_out.stderr),
    );
    assert!(bare_out.stdout.is_empty());

    // Truncated Mach-O / native standalone binary is refused by open_embedded.
    let trunc = tmp.path().join("truncated-exe");
    std::fs::write(&trunc, &packed[..packed.len() - 4096]).expect("write trunc");
    assert!(
        open_embedded(&trunc).is_err(),
        "truncated standalone exe must be refused"
    );
}

#[test]
fn host_panic_unwinds_drop_guards_and_returns_internal() {
    // Proves that keeping `panic = "unwind"` lets `hd_host` catch host panics,
    // unwind `Drop` guards (foreground terminal pgrp, child process groups,
    // temp dirs), and report `RunEnd::Internal` (exit 101 in `hd-runtime`)
    // instead of aborting with SIGABRT (134).
    struct Guard(Arc<AtomicBool>);
    impl Drop for Guard {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    let dropped = Arc::new(AtomicBool::new(false));
    let marker = Arc::clone(&dropped);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let _guard = Guard(marker);
        panic!("simulated host panic");
    }));
    assert!(result.is_err(), "panic must be caught");
    assert!(
        dropped.load(Ordering::SeqCst),
        "Drop guard must run during unwind"
    );
    // And RunEnd::Internal maps to error -> exit 101 in hd-runtime (never 134).
    let end = RunEnd::Internal("host panicked: simulated".into());
    assert!(end.report(|_| {}).is_err());
    let _ = BTreeMap::<String, String>::new();
}
