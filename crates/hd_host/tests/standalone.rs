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

/// Windows has the network's providers in Rust, and macOS its TLS. Only `Network::ALL`
/// names them, so no other stub may hold them.
#[test]
fn a_runtime_without_the_network_has_no_tls() {
    let has_tls = |offline| {
        let stub = std::fs::read(find_runtime_stub(offline)).expect("read stub");
        stub.windows(6).any(|at| at == b"tls13 ")
    };
    assert_eq!(has_tls(false), cfg!(any(windows, target_os = "macos")));
    assert!(!has_tls(true), "something names `Network::ALL`");
}
