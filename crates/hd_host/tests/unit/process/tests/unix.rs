use crate::process::tests::{request, run};
use std::path::PathBuf;

/// A private temporary path for a fixture's process IDs.
fn pid_path(label: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "hd-process-{label}-{}-{}.pid",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}

#[test]
fn no_shebang_executable_uses_rust_standard_spawning_behavior() {
    let path = pid_path("no-shebang").with_extension("sh");
    // Other tests fork concurrently. A writer opened in this process can
    // be inherited by their children before exec closes it, making either
    // spawn below fail with ETXTBSY. Only this helper child opens the
    // writer, and it exits before either spawn, so neither can race it.
    let created = std::process::Command::new("/bin/sh")
        .args([
            "-c",
            "umask 077; set -C; printf '%s\\n' \"$2\" > \"$1\" && chmod 700 \"$1\"",
            "hd-no-shebang-fixture",
        ])
        .arg(&path)
        .arg("printf '%s' \"$1\"; exit 6")
        .output()
        .unwrap();
    assert!(
        created.status.success(),
        "cannot create fixture: {}",
        String::from_utf8_lossy(&created.stderr)
    );
    let expected = std::process::Command::new(&path).arg("argument").output();
    let result = run(request(path.to_str().unwrap(), &["argument".into()], &[]));
    std::fs::remove_file(&path).unwrap();
    if let Ok(expected) = expected {
        let (out, err, status, _) = result.unwrap();
        assert_eq!(out, expected.stdout);
        assert_eq!(err, expected.stderr);
        assert_eq!(status, expected.status.code().unwrap_or(128));
    } else {
        assert_eq!(result.unwrap_err().kind(), expected.unwrap_err().kind());
    }
}

// This byte-name fixture needs a filesystem that accepts non-UTF-8 names;
// the macOS runner rejects its creation with EPERM. Linux exercises it in CI.
#[cfg(target_os = "linux")]
#[test]
fn native_executable_paths_preserve_non_utf8_bytes() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt as _;
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join(OsString::from_vec(vec![b'p', 255]));
    // libtest reads Unicode argv (including argv[0]) before handling --help;
    // using the test harness itself tests libtest instead of native spawning.
    // The system shell accepts the native byte name and provides a fixed oracle.
    // A link, not a copy: a child another test forks while a copy is open for
    // writing holds it open, and running it then fails with ETXTBSY.
    std::os::unix::fs::symlink("/bin/sh", &path).unwrap();
    let mut req = request(
        "logical-name",
        &["-c".into(), "printf native-byte-path".into()],
        &[],
    );
    req.program = path.into_os_string();
    let (out, err, status, _) = run(req).unwrap();
    assert_eq!(status, 0, "stderr: {}", String::from_utf8_lossy(&err));
    assert_eq!(out, b"native-byte-path");
    assert!(err.is_empty(), "stderr: {}", String::from_utf8_lossy(&err));
}
