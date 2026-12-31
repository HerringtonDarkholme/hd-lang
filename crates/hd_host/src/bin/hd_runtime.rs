//! Standalone executable runtime stub (`hd-runtime`).
//!
//! When packaged via `hd_host::standalone::package`, opens the embedded
//! `.native` image and build-time configuration directly from `current_exe()`
//! without copying code pages, enforces the baked capability grants, preserves
//! exit codes and signals, and lazily loads the embedded `frames_stage.native`
//! image only on a panic to print source file/line backtraces.
#![allow(unsafe_code)]

use std::path::PathBuf;
use std::process::ExitCode;

use hd_run::{Grants, HostSetup, Limits, RunEnd, artifact::Native};

fn main() -> ExitCode {
    let exe = match std::env::current_exe() {
        Ok(path) => path,
        Err(why) => {
            eprintln!("error: cannot locate executable: {why}");
            return ExitCode::from(101);
        }
    };
    match hd_host::standalone::open_embedded(&exe) {
        Ok(embedded) => {
            let args: Vec<String> = std::env::args().skip(1).collect();
            let setup = HostSetup {
                grants: embedded.config.grants,
                limits: Limits {
                    fuel: None,
                    wall_ms: embedded.config.wall_ms,
                },
                args,
                program: embedded.config.program,
            };
            run(
                &embedded.native,
                &setup,
                embedded.config.frames_image.as_deref(),
            )
        }
        Err(hd_host::standalone::OpenError::Corrupted(why)) => {
            eprintln!("error: {why}");
            ExitCode::from(101)
        }
        Err(hd_host::standalone::OpenError::NotPackaged(embedded_err)) => {
            // Bare stub invocation (for benchmarks and direct testing): only
            // when the binary itself has no embedded payload and an explicit
            // `.native` path is passed as argv[1].
            let mut args = std::env::args().skip(1);
            let Some(path) = args.next() else {
                eprintln!("error: {embedded_err}");
                return ExitCode::from(101);
            };
            let native = match Native::open(&PathBuf::from(&path)) {
                Ok(native) => native,
                Err(why) => {
                    eprintln!("error: {why}");
                    return ExitCode::from(101);
                }
            };
            let setup = HostSetup {
                grants: Grants::default(),
                limits: Limits::default(),
                args: args.collect(),
                program: path,
            };
            run(&native, &setup, None)
        }
    }
}

fn run(native: &Native, setup: &HostSetup, frames_image: Option<&[u8]>) -> ExitCode {
    // Enforce `cli.cap.total.refuse`: if any baked grant is `Limit::Deny` and
    // the module imports that std capability (`hd:<Key>`), refuse startup with
    // exit status 101 before running any guest code. Zero work when no capability
    // is denied.
    if setup
        .grants
        .limits()
        .any(|(_, limit)| matches!(limit, hd_run::Limit::Deny))
        && let Ok(imports) = hd_run::module_imports(&native.metadata)
    {
        for (module, _) in imports {
            if let Some(cap) = module.strip_prefix("hd:")
                && !matches!(cap, "rt" | "prim")
                && !cap.starts_with("pkg:")
                && !setup.grants.allows(cap)
            {
                eprintln!(
                    "error: denied-capability: the program needs {cap}, which `{cap} = false` in hd.toml denies, so it does not start"
                );
                return ExitCode::from(101);
            }
        }
    }
    // SAFETY: `native` is either embedded in this signed/validated executable
    // or explicitly chosen by the caller and held open across the run.
    let ended = unsafe {
        hd_host::run_native(
            native,
            setup,
            hd_host::HostIo::process(),
            &hd_host::RunOptions::default(),
        )
    };
    let ended = match ended {
        Ok(ended) => ended,
        Err(why) => {
            eprintln!("error: {why}");
            return ExitCode::from(101);
        }
    };
    match ended.report(|s| eprint!("{s}")) {
        Ok(code) => {
            if let RunEnd::Panic { frames, .. } = &ended
                && !frames.is_empty()
                && let Some(stage_bytes) = frames_image
            {
                match native.full_metadata().and_then(|meta| {
                    // SAFETY: `stage_bytes` was embedded alongside this executable.
                    unsafe { hd_host::standalone::format_panic_frames(stage_bytes, &meta, frames) }
                }) {
                    Ok(lines) => eprint!("{lines}"),
                    Err(why) => eprintln!("warning: cannot read panic line table: {why}"),
                }
            }
            ExitCode::from(code)
        }
        Err(why) => {
            eprintln!("error: {why}");
            ExitCode::from(101)
        }
    }
}
