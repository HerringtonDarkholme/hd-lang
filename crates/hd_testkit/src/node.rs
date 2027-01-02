//! The Node that tests run: `node` from PATH.

use std::ffi::OsStr;
use std::process::Command;
use std::sync::Once;

/// The oldest Node that hd runs on: `engines.node` of the repository's
/// `package.json`.
fn oldest() -> &'static str {
    let package = include_str!("../../../package.json");
    let engines = package
        .split_once("\"engines\"")
        .map_or("", |(_, rest)| rest);
    engines.split('"').nth(3).unwrap_or_default()
}

/// Node's program, once this process knows that it is new enough.
///
/// # Panics
/// PATH has no Node of the major version that hd needs, or a newer one.
#[must_use]
pub fn binary() -> &'static OsStr {
    static CHECKED: Once = Once::new();
    CHECKED.call_once(|| {
        // cost: one process start for each test process.
        let mut command = Command::new("node");
        command
            .arg("--version")
            .stdout(std::process::Stdio::piped());
        let ran = hd_base::process::synchronized(|| command.spawn())
            .and_then(std::process::Child::wait_with_output);
        let version = ran.map_or_else(
            |e| e.to_string(),
            |out| String::from_utf8_lossy(&out.stdout).trim().to_owned(),
        );
        let major = |version: &str| -> Option<u32> {
            version
                .trim_start_matches('v')
                .split('.')
                .next()?
                .parse()
                .ok()
        };
        let oldest = oldest();
        assert!(
            major(&version) >= major(oldest),
            "the tests need Node.js {oldest} or later on PATH, which has: {version}. Install it."
        );
    });
    OsStr::new("node")
}

/// A command that starts [`binary`] in a process group of its own.
///
/// # Panics
/// As [`binary`].
#[must_use]
pub fn command() -> Command {
    #[cfg_attr(not(unix), expect(unused_mut, reason = "only Unix has process groups"))]
    // cost: one process start for each call, which a test makes for itself.
    let mut command = Command::new(binary());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    command
}
