//! `hd --owned PARENT PROGRAM ARG...`: runs PROGRAM in this process, which the kernel kills
//! once PARENT has ended. Only the child can ask for that, and the program `hd`, which starts
//! it, has no code between its fork and its exec (`selfhost/src/native/child.hd`).
//!
//! cost: the start of this process, and no thread or allocation of `hd`.

use std::ffi::OsString;
use std::os::unix::process::CommandExt as _;
use std::process::{Command, ExitCode};

/// Becomes the program, if the command line is such a one.
pub(crate) fn exec() -> Option<ExitCode> {
    let mut args = std::env::args_os().skip(1);
    args.next().filter(|word| word == "--owned")?;
    Some(crate::fail(&match run(args) {
        Ok(never) => match never {},
        Err(why) => format!("node: {why}"),
    }))
}

fn run(mut args: impl Iterator<Item = OsString>) -> Result<std::convert::Infallible, String> {
    let parent = args.next().and_then(|n| n.to_str()?.parse().ok());
    let program = args.next().ok_or("no program")?;
    nix::sys::prctl::set_pdeathsig(nix::sys::signal::Signal::SIGKILL).map_err(|e| e.to_string())?;
    // A parent that ended before sends nothing any more.
    if parent != Some(nix::unistd::getppid().as_raw()) {
        return Err("its owner has ended".to_owned());
    }
    Err(Command::new(program).args(args).exec().to_string())
}
