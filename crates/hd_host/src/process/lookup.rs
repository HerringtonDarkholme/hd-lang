//! The shared PATH/PATHEXT resolver, off the guest's program thread.
//! Commands retain `OsString` paths through spawn; only a public `Path` result
//! needs UTF-8 conversion. Absolute lookup never needs a current-directory read.
use crate::abi::{Path, ProcessError};
use crate::codec::encode;
use crate::host::offload::{finished, not_completed, pending};
use crate::host::{Host, Ret, text as argument_text, usize_arg};
use crate::runtime::reactor::Done;
use hd_engine::{Caller, Val};
use std::io;
use std::path::PathBuf;

pub(crate) async fn resolve(
    program: std::ffi::OsString,
    cwd: Option<PathBuf>,
    env: Vec<(String, Option<String>)>,
    cleared: bool,
) -> io::Result<Option<PathBuf>> {
    // cost: one blocking job per requested lookup; the shared resolver probes
    // only supplied candidates, stopping at the first success. No child starts.
    tokio::task::spawn_blocking(move || {
        let cwd = match cwd {
            Some(cwd) => cwd,
            None if std::path::Path::new(&program).is_absolute() => PathBuf::new(),
            None => std::env::current_dir()?,
        };
        hd_run::process_path::resolve(program.as_ref(), &cwd, &env, cleared)
    })
    .await
    .map_err(io::Error::other)?
}

pub(crate) fn text(path: PathBuf) -> io::Result<String> {
    path.into_os_string()
        .into_string()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "executable path is not UTF-8"))
}

pub(crate) async fn required(
    program: std::ffi::OsString,
    cwd: Option<PathBuf>,
    env: Vec<(String, Option<String>)>,
    cleared: bool,
) -> io::Result<std::ffi::OsString> {
    resolve(program, cwd, env, cleared)
        .await?
        .map(PathBuf::into_os_string)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "program not found"))
}

fn error(name: String, error: &io::Error) -> ProcessError {
    if error.kind() == io::ErrorKind::PermissionDenied {
        ProcessError::PermissionDenied { program: name }
    } else {
        ProcessError::Other {
            message: error.to_string(),
        }
    }
}

pub(crate) fn call(
    finish: bool,
    caller: &mut Caller<'_, Host>,
    params: &[Val],
) -> hd_engine::Result<Ret> {
    if finish {
        return match finished(caller, params)? {
            Done::ProcessLookup(encoded) => Ok(Ret::encoded(encoded)),
            _ => Err(not_completed()),
        };
    }
    let name = argument_text(caller, usize_arg(params, 0)?)?;
    let host = caller.data_mut();
    let ready = |result: Result<Option<Path>, ProcessError>| Ret::ready(encode(&result));
    if !host.grants.covers_name("Process", &name) {
        return ready(Err(ProcessError::NotGranted));
    }
    if name.contains('\0') {
        return ready(Err(ProcessError::Other {
            message: "program name contains a NUL byte".into(),
        }));
    }
    if name.is_empty() {
        return ready(Ok(None));
    }
    #[cfg(feature = "compiler")]
    if let Some(environment) = &host.environment
        && host.testing.is_some()
    {
        return ready(Ok(environment
            .children
            .iter()
            .any(|child| child.name == name)
            .then_some(Path(name))));
    }
    #[cfg(feature = "compiler")]
    let cwd = host.environment.as_ref().map(|e| e.cwd.clone());
    #[cfg(not(feature = "compiler"))]
    let cwd: Option<std::path::PathBuf> = None;
    let env = host.env_overlay.edits();
    let cleared = host.env_overlay.cleared;
    pending(
        host.reactor.offload(async move {
            let result = match resolve(name.clone().into(), cwd, env, cleared).await {
                Ok(path) => path
                    .map(text)
                    .transpose()
                    .map(|p| p.map(Path))
                    .map_err(|e| error(name, &e)),
                Err(e) => Err(error(name, &e)),
            };
            Done::ProcessLookup(encode(&result))
        }),
        |message| {
            encode(&Err::<Option<Path>, _>(ProcessError::Other {
                message: message.into(),
            }))
        },
    )
}
