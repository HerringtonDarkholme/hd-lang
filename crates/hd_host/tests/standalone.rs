//! What the runtimes of standalone executables hold (`hd_host::standalone`). What they do with
//! a program is in `crates/hd_command/tests/command/tests/standalone.hd`.

use std::path::{Path, PathBuf};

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
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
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
