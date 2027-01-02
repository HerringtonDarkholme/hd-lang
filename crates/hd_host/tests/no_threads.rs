//! A program whose host calls do not block starts no thread for them. Its own
//! test binary, so no other test in the process starts one.

#[path = "support/hd_source.rs"]
mod hd_source;

use hd_host::{EngineConfig, pool_started, run_captured};
use hd_run::{Grants, HostSetup, Limits};
use hd_testkit::builds::program_wasm;

#[test]
fn hello_starts_no_thread() {
    let ran = run_main("pub fn main() -> void $ Console:\n    println(42)\n");
    assert_eq!((ran.status, ran.stdout.as_slice()), (0, &b"42\n"[..]));
    assert!(!pool_started());
}

/// `std-fs.special-file`: a regular file and a directory run inline, so
/// an `Fs` program that touches only those starts no thread for them.
#[test]
fn calls_on_regular_files_start_no_thread() {
    let dir = std::env::temp_dir().join(format!("hd-io-fs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("makes a directory");
    let file = dir.join("data.txt");
    let source = format!(
        "use std.fs.{{FsRead, FsWrite, read_text, write_text}}\nuse std.path.Path\n\npub fn main!() -> void $ Console + FsRead + FsWrite:\n    _ := write_text!(Path({file}), \"inline\")\n    println(read_text!(Path({file})).unwrap_or(\"failed\"))\n    println(read_text!(Path({dir})).is_ok())\n",
        file = hd_source::hd_path(&file),
        dir = hd_source::hd_path(&dir),
    );
    let ran = run_main(&source);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        (
            ran.status,
            String::from_utf8_lossy(&ran.stdout).into_owned()
        ),
        (0, "inline\nfalse\n".to_owned())
    );
    assert!(!pool_started());
}

fn run_main(source: &str) -> hd_host::Captured {
    let wasm = program_wasm(source, "checked native").expect("hello builds");
    let setup = HostSetup {
        grants: Grants::default(),
        limits: Limits::default(),
        args: vec![],
        program: "hello".into(),
    };
    run_captured(EngineConfig::default(), &wasm, &setup).expect("the program runs")
}
