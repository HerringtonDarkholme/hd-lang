//! Exercise a real pipe/CLOEXEC gap without depending on scheduler timing.
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::TryLockError;
use std::time::{Duration, Instant};

const GAP: &str = "HD_TEST_PIPE_GAP";

struct Release(PathBuf);
impl Drop for Release {
    fn drop(&mut self) {
        let _ = std::fs::write(&self.0, []);
    }
}
struct Holder(Child);
impl Drop for Holder {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn check(base: &Path, operation: impl FnOnce() -> Result<(), String> + Send) -> Result<(), String> {
    std::fs::write(base.with_extension("arm"), []).map_err(|e| e.to_string())?;
    // cost: one worker and one four-byte operation; no recursive execution.
    std::thread::scope(|scope| {
        let mut release = Some(Release(base.with_extension("release")));
        let worker = scope.spawn(operation);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !base.with_extension("ready").exists() {
            if Instant::now() >= deadline {
                return Err("the operation did not reach the pipe/CLOEXEC gap".into());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        // The C fixture is paused inside the real pipe() call, before Rust
        // can set CLOEXEC. Select a deterministic schedule: an unprotected
        // spawn runs before CLOEXEC, while a protected spawn must run after it.
        let locked = match hd_base::process::FORK_LOCK.try_lock() {
            Err(TryLockError::WouldBlock) => true,
            Ok(guard) => {
                drop(guard);
                false
            }
            Err(TryLockError::Poisoned(error)) => {
                drop(error.into_inner());
                false
            }
        };
        if locked {
            drop(release.take());
        }
        // cost: one owned long-lived child per isolated schedule, killed/reaped
        // on every return path. Injection never propagates into system binaries.
        let mut command = Command::new("/bin/sleep");
        command
            .arg("30")
            .env_remove("DYLD_INSERT_LIBRARIES")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // cost: one start; lock ends before checking EOF or waiting.
        let mut holder =
            Holder(hd_base::process::synchronized(|| command.spawn()).map_err(|e| e.to_string())?);
        // In the broken path the holder now owns the live stdin writer;
        // only now let Rust set CLOEXEC. EOF must actually fail there.
        drop(release);
        let result = worker
            .join()
            .map_err(|_| "pipe worker panicked".to_owned())?;
        if holder.0.try_wait().map_err(|e| e.to_string())?.is_some() {
            return Err("the other child exited before the EOF assertion".into());
        }
        result
    })
}

/// Run one isolated schedule locally and 50 consecutively in CI.
/// The selected child creates no further test child, bounding re-exec depth at one.
pub fn run(
    case: &str,
    operation: impl FnOnce() -> Result<(), String> + Send,
) -> Result<(), String> {
    if let Some(base) = std::env::var_os(GAP) {
        return check(Path::new(&base), operation);
    }
    let scratch = crate::Scratch::new("../../target/tmp", "pipe-gap");
    let source = scratch.join("pipe-gap.c");
    std::fs::write(&source, include_str!("pipe_race.c")).map_err(|e| e.to_string())?;
    let dylib = scratch.join("pipe-gap.dylib");
    // cost: compile one fixed C fixture once per test, independent of repetitions.
    let mut compile = Command::new("cc");
    compile
        .args(["-dynamiclib", "-std=c11", "-Wall", "-Wextra", "-Werror"])
        .arg(source)
        .arg("-o")
        .arg(&dylib);
    let output = crate::cdylib::output_within(compile, Duration::from_secs(30))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into());
    }
    let dylib = hd_base::path::canonicalize(dylib).map_err(|e| e.to_string())?;
    let executable = std::env::current_exe().map_err(|e| e.to_string())?;
    let repetitions = if std::env::var_os("CI").is_some() {
        50
    } else {
        1
    };
    for iteration in 0..repetitions {
        // cost: one bounded test re-exec per schedule, no accumulating history.
        let mut child = Command::new(&executable);
        child
            .args(["--exact", case, "--nocapture"])
            .env(
                GAP,
                hd_base::path::canonicalize(&*scratch)
                    .map_err(|e| e.to_string())?
                    .join(format!("gap-{iteration}")),
            )
            .env("DYLD_INSERT_LIBRARIES", &dylib);
        let output = crate::cdylib::output_within(child, Duration::from_secs(15))?;
        if !output.status.success() {
            return Err(format!(
                "iteration {iteration}: {}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ));
        }
    }
    eprintln!("{repetitions} consecutive locked pipe-gap/EOF cases passed");
    Ok(())
}
