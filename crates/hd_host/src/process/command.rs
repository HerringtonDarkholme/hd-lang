//! What the host checks of a command before anything starts it, and what it starts for
//! a program that a test case names. Every check comes before the child, in the Node
//! host's order, so a command that is refused changes nothing.

use std::path::{Path, PathBuf};

use crate::abi::{Command, ProcessError, ProcessOutput, Stdio};
use crate::codec::{Dec, Enc, Wire as _, encode};
use crate::host::Host;

/// What is decided of a command.
pub(crate) enum Checked {
    /// The encoded result of a refused start: no child runs.
    Refused(Enc),
    Accepted(Box<Accepted>),
}

/// A command to start.
pub(crate) struct Accepted {
    pub(crate) command: Command,
    /// The name that the program gave, if the command starts another one for it.
    pub(crate) name: Option<String>,
}

/// The checks of `bytes`: the grant, the name, then NUL bytes, then the working
/// directory and the outputs.
///
/// A test case may start the programs of its package alone (`cli.test.process`), by
/// their names, which the grant covers; no name reaches `PATH`. Its command comes back
/// with absolute paths, since the case's directory need not be this process's.
///
/// cost: linear in the command; one look at the directory, and the walk of a grant for
/// each output that appends.
pub(crate) fn check(bytes: &[u8], host: &Host) -> hd_engine::Result<Checked> {
    let mut command = Command::dec(&mut Dec::new(bytes))?;
    let refused = |error| Ok(Checked::Refused(failed(error)));
    let grants = &host.grants;
    if !grants.covers_name("Process", &command.program) {
        return refused(ProcessError::NotGranted);
    }
    #[cfg(feature = "compiler")]
    let (named, base) = match &host.environment {
        None => (None, None),
        Some(environment) => {
            let Some(child) = environment.named(&command.program) else {
                let program = command.program;
                return refused(ProcessError::NotFound { program });
            };
            (Some(child), Some(environment.cwd.as_path()))
        }
    };
    #[cfg(not(feature = "compiler"))]
    let base: Option<&Path> = None;
    if command.program.is_empty() {
        let program = command.program;
        return refused(ProcessError::NotFound { program });
    }
    if let Some(message) = validate(&command) {
        return refused(ProcessError::Other { message });
    }
    if let Err(error) = resolve(&mut command, host, base) {
        return refused(error);
    }
    #[cfg(feature = "compiler")]
    let name = named.map(|child| {
        let args = child.args.iter().cloned();
        command.args.splice(..0, args);
        std::mem::replace(&mut command.program, child.program.clone())
    });
    #[cfg(not(feature = "compiler"))]
    let name = None;
    Ok(Checked::Accepted(Box::new(Accepted { command, name })))
}

/// Checks the directory and the outputs of `command`. A directory that does not exist
/// is refused here, so that it does not read as a missing program. A relative output
/// path is from the caller's directory, whatever the child's. With a `base`, which a
/// test case has, each path becomes absolute.
fn resolve(command: &mut Command, host: &Host, base: Option<&Path>) -> Result<(), ProcessError> {
    let other = |message| ProcessError::Other { message };
    let text = |path: PathBuf| path.to_string_lossy().into_owned();
    match (&mut command.current_dir, base) {
        (Some(dir), base) => {
            let at = base.map_or_else(|| PathBuf::from(&dir.0), |base| base.join(&dir.0));
            if !at.is_dir() {
                return Err(other(format!("working directory not found: {}", dir.0)));
            }
            if base.is_some() {
                dir.0 = text(at);
            }
        }
        (None, Some(base)) => {
            command.current_dir = Some(crate::abi::Path(text(base.to_path_buf())));
        }
        (None, None) => {}
    }
    let outputs = [&mut command.stdout, &mut command.stderr];
    for stream in outputs {
        let Some(Stdio::Append { path }) = stream else {
            continue;
        };
        let from = match base {
            Some(base) => base.to_path_buf(),
            None => std::env::current_dir()
                .map_err(|error| other(format!("cannot resolve output directory: {error}")))?,
        };
        if !(host.grants).covers_path("FsWrite", Path::new(&path.0), &from) {
            return Err(ProcessError::OutputNotGranted {
                path: path.0.clone(),
            });
        }
        if base.is_some() {
            path.0 = text(from.join(&path.0));
        }
    }
    Ok(())
}

/// The encoded result of `which` of the text `name` in a test case, or `None` outside
/// one. A program of its package has no path but its name.
pub(crate) fn find(host: &Host, name: &[u8]) -> Option<Enc> {
    #[cfg(feature = "compiler")]
    {
        let environment = host.environment.as_ref()?;
        let name = String::from_utf8_lossy(name).into_owned();
        let granted = host.grants.covers_name("Process", &name);
        if granted && name.contains('\0') {
            // The refusal of any run.
            return None;
        }
        Some(encode(&if granted {
            let found = environment.named(&name).is_some();
            Ok(found.then_some(crate::abi::Path(name)))
        } else {
            Err(ProcessError::NotGranted)
        }))
    }
    #[cfg(not(feature = "compiler"))]
    {
        let _ = (host, name);
        None
    }
}

/// The grants of the program that serves the calls of this host. That of a test case
/// starts what [`check`] names for it, and has the directory of this process, so an
/// entry for files is its absolute path there.
///
/// cost: one copy of the grants, for the instance's first served call.
#[cfg(unix)]
pub(crate) fn granted(host: &Host) -> hd_run::Grants {
    #[cfg(feature = "compiler")]
    if let Some(environment) = &host.environment {
        use hd_run::Limit;
        let here = |entry: &String| match entry.as_str() {
            // `cli.cap.scope.path.temp`
            "temp" => entry.clone(),
            path => environment.cwd.join(path).to_string_lossy().into_owned(),
        };
        let limits = (host.grants.limits()).filter(|(key, _)| *key != "Process");
        let limits = limits.map(|(key, limit)| {
            let limit = match limit {
                Limit::Entries(entries) if matches!(key, "FsRead" | "FsWrite") => {
                    Limit::Entries(entries.iter().map(here).collect())
                }
                limit => limit.clone(),
            };
            (key.to_owned(), limit)
        });
        let mut grants = hd_run::Grants::with_limits(limits);
        grants.consent = host.grants.consent.clone();
        return grants;
    }
    host.grants.clone()
}

/// `run`'s result for a program that did not run.
pub(crate) fn failed(error: ProcessError) -> Enc {
    encode(&Err::<ProcessOutput, _>(error))
}

/// The first reason a command cannot start, in the Node host's order.
fn validate(call: &Command) -> Option<String> {
    if call.program.contains('\0') {
        return Some("program name contains a NUL byte".into());
    }
    if let Some(index) = call.args.iter().position(|arg| arg.contains('\0')) {
        return Some(format!("process argument {index} contains a NUL byte"));
    }
    if let Some(index) = call
        .env
        .iter()
        .position(|(name, _)| name.is_empty() || name.contains(['=', '\0']))
    {
        return Some(format!(
            "process environment name {index} is empty or holds = or a NUL byte"
        ));
    }
    if let Some(index) = call
        .env
        .iter()
        .position(|(_, value)| value.as_ref().is_some_and(|value| value.contains('\0')))
    {
        return Some(format!(
            "process environment value {index} contains a NUL byte"
        ));
    }
    if call
        .current_dir
        .as_ref()
        .is_some_and(|dir| dir.0.contains('\0'))
    {
        return Some("working directory contains a NUL byte".into());
    }
    if matches!(call.stdout, Some(Stdio::Stdout)) {
        return Some("Stdio.Stdout is valid only for stderr".into());
    }
    for (name, stream) in [("stdout", &call.stdout), ("stderr", &call.stderr)] {
        if let Some(Stdio::Append { path }) = stream
            && path.0.contains('\0')
        {
            return Some(format!("{name} output path contains a NUL byte"));
        }
    }
    None
}

/// Why no child may have the input of `call`, if that is so.
pub(super) fn refused_input(call: &Command) -> Option<&'static str> {
    match call.input {
        Some(Stdio::Append { .. }) => Some("standard input cannot append to a path"),
        Some(Stdio::Stdout) => Some("Stdio.Stdout is valid only for stderr"),
        _ => None,
    }
}
