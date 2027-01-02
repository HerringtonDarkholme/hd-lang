//! Filesystem providers with native errors and scoped grants. Grants are
//! checked against resolved paths before any filesystem access, and under
//! a grant with scope entries every operation resolves under the handle of
//! a granted directory (`sandbox`), so a path cannot leave the grant
//! between the check and the open.
//!
//! A regular file or a directory runs inline on the program thread, with
//! the deadline checked before and after (`api::start`). A special file (a
//! FIFO, a device, a named pipe) can wait on another process, so its call
//! runs blocking `std::fs` on a thread for that (`runtime/pool.rs`) and `.finish`
//! delivers the result (`std-fs.special-file`). Aborting it only drops the
//! result: the spec gives a special file no deadline guarantee beyond "the
//! program is not blocked" (`std-fs.special-file.deadline`).
//!
//! `call` is the provider of `FsRead` and `FsWrite`; `api` decodes and
//! checks each call, `ops` and `io` do it, and `sandbox` holds the granted
//! directories' handles. `open`'s files and their reads are `file`'s.

use hd_engine::{Caller, Val};

use crate::abi::HostMethod;
use crate::host::offload::{finished, not_completed, pending};
use crate::host::{Host, Ret, Stop, bytes};
use crate::runtime::reactor::Done;

pub(crate) mod api;
pub(crate) mod durable;
pub(crate) mod file;
pub(crate) mod io;
pub(crate) mod ops;
pub(crate) mod sandbox;
pub(crate) mod temp;

pub(crate) use api::{read_file_until, write_file_until};
pub(crate) use sandbox::Sandbox;

/// An `FsRead` or `FsWrite` call's `.start`, or its `.finish` when
/// `finish`.
pub(crate) fn call(
    method: &'static HostMethod,
    finish: bool,
    caller: &mut Caller<'_, Host>,
    params: &[Val],
) -> hd_engine::Result<Ret> {
    // A `File` or `FileWriter` method: the model names a handle's methods
    // `Handle.method` (`handles` of the table), and its traits' own plainly.
    if method.name.contains('.') {
        return file::call(method.id, finish, caller, params);
    }
    if finish {
        return match finished(caller, params)? {
            Done::Fs(encoded) => Ok(Ret::encoded(encoded)),
            // A special file's `open` or `create`, done on the blocking pool.
            Done::Opened(opened, access, path) => Ok(Ret::encoded(file::issue(
                caller.data_mut(),
                opened,
                true,
                access,
                path,
            ))),
            _ => Err(not_completed()),
        };
    }
    let module = method.trait_.module();
    let key = module.strip_prefix("hd:").unwrap_or(module);
    let b = bytes(caller, params, 0)?;
    let host = caller.data_mut();
    let deadline = host.deadline();
    let cwd = crate::host::working_directory(host.environment.as_ref(), &mut host.process_cwd)
        .map_err(|e| Stop::Internal(e.to_string()))?;
    let durable = host.durable.is_some();
    let how = api::How {
        deadline,
        durable,
        temp_name: if durable && method.name.starts_with("create_temp_dir") {
            host.temp_names.pop_front()
        } else {
            None
        },
    };
    match api::start(key, method.name, &b, &host.grants, &host.sandbox, how, cwd)? {
        api::Start::Ready(e) => Ret::ready(e),
        api::Start::Temporary(directory) => Ret::temporary(directory),
        api::Start::Opened(opened, access, path) => {
            Ret::ready(file::issue(host, opened, false, access, path))
        }
        api::Start::Run(job) => pending(
            host.reactor.block(
                None,
                move || job.run(),
                || Done::Fs(api::not_run("the file operation failed")),
            ),
            api::not_run,
        ),
    }
}

/// A durable engine's probe `hd_run::durable::READ_PART`: args `(Path, u64,
/// u64)`, the file, where to start and the most bytes to read.
///
/// cost: those bytes, whatever the length of the file.
pub(crate) fn read_part(cwd: &std::path::Path, args: &[u8]) -> hd_engine::Result<Vec<u8>> {
    use std::io::{Read as _, Seek as _};
    let mut d = crate::codec::Dec::new(args);
    let crate::abi::Path(path) = crate::codec::Wire::dec(&mut d)?;
    let (at, most) = (d.leb()?, d.leb()?);
    let read = || -> std::io::Result<Vec<u8>> {
        let mut file = std::fs::File::open(cwd.join(path))?;
        file.seek(std::io::SeekFrom::Start(at))?;
        let mut bytes = Vec::new();
        file.take(most).read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    Ok(crate::codec::encode(&read().ok()).into_bytes())
}

/// A durable engine's probe of the `FsRead` or `FsWrite` method `method`
/// with the argument bytes `args`, relative paths under `cwd`
/// (`host/boundary.rs`): the same provider entry as the import, with the
/// runtime's authority (no grant limit, no sandbox) and no deadline, run
/// to its end on this thread. Only a call that ends in its encoded result
/// may be probed: not `open`, `create` or `create_temp_dir`, whose result
/// is a resource.
pub(crate) fn probe(
    cwd: &std::path::Path,
    key: &str,
    method: &str,
    args: &[u8],
) -> hd_engine::Result<Vec<u8>> {
    let grants = hd_run::Grants::default();
    let how = api::How::default();
    match api::start(key, method, args, &grants, &Sandbox::default(), how, cwd)? {
        api::Start::Ready(e) => Ok(e.into_bytes()),
        api::Start::Run(job) => Ok(job.run_blocking().into_bytes()),
        api::Start::Temporary(_) | api::Start::Opened(..) => Err(Stop::Internal(format!(
            "a durable engine cannot probe `{method}`, which makes a resource"
        ))
        .into()),
    }
}
