//! Host-instance lifetime is outside the HD program: the parent checks the
//! original path after each host has closed its instance and all resources.
use hd_driver::EngineTarget;
use hd_run::{Grants, HostSetup, Limits};
use hd_run_wasmtime::{EngineConfig, run_captured};
use hd_testkit::stages::{Build, Program, node_host, program_wasm};
use std::{path::PathBuf, time::Duration};

#[test]
fn published_temp_directories_belong_to_the_guest_after_both_hosts_exit()
-> Result<(), Box<dyn std::error::Error>> {
    let program = Program::new(include_str!("../../programs/temp-dir-lifetime.hd"))?;
    for (optimized, checked) in [(false, false), (false, true), (true, false)] {
        let build = Build {
            target: EngineTarget::Wasmtime,
            release: optimized,
            checked,
            ..Build::default()
        };
        let wasm = program_wasm(&program, build).map_err(|error| format!("{error:?}"))?;
        for mode in ["keep", "alias", "raw", "dispose"] {
            let setup = HostSetup {
                grants: Grants::default(),
                limits: Limits::default(),
                args: vec![mode.into()],
                program: "temp-dir-lifetime".into(),
            };
            let native = run_captured(EngineConfig::default(), &wasm, &setup)?;
            assert_eq!(
                native.status,
                0,
                "{}",
                String::from_utf8_lossy(&native.stderr)
            );
            check_path(&native.stdout, mode)?;
            let node = node_host::run(&wasm, &[mode], Duration::from_secs(20))?;
            assert_eq!(node.exit, 0, "{}", String::from_utf8_lossy(&node.stderr));
            check_path(&node.stdout, mode)?;
        }
    }
    Ok(())
}

fn check_path(output: &[u8], mode: &str) -> Result<(), Box<dyn std::error::Error>> {
    let path = PathBuf::from(std::str::from_utf8(output)?.trim());
    assert!(
        path.file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with("hd-publish-"))
    );
    let present = path.exists();
    let content = if present {
        std::fs::read(path.join("sentinel"))?
    } else {
        Vec::new()
    };
    // The parent owns probe cleanup even when a lifetime assertion fails.
    if present {
        std::fs::remove_dir_all(&path)?;
    }
    assert_eq!(present, mode != "dispose", "{mode}: {}", path.display());
    if present {
        assert_eq!(content, b"retained");
    }
    Ok(())
}
