use hd_host_abi::messages;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Instant;

use hd_run::Grants;

use crate::abi::{self, Entry, FsError};
use crate::codec::{Dec, Enc, Wire, encode, encode_in};
use crate::runtime::reactor::Done;

use super::file::Access;
use super::io::{open, open_read, read, write};
use super::ops::{Env, at, run};
use super::sandbox::{Place, Sandbox, Stat, is_escape};

/// The methods that open the path, so that a special file can make them
/// wait. The others never open it, or fail at once on it.
const OPENING: &[&str] = &[
    "open",
    "open_options",
    "create",
    "read_bytes",
    "read_text",
    "write_bytes",
    "write_text",
    "append_text",
    "append_bytes",
];

/// What `.start` of an `Fs` method does.
pub enum Start {
    /// A fresh directory retains ownership until its path reply enters hd.
    Temporary(super::temp::Directory),
    /// The result, at once: a refusal, an error, or a regular file or a
    /// directory, which run inline on the program thread.
    Ready(Enc),
    /// A special file (`std-fs.special-file`): the call waits on the
    /// blocking pool, and `.finish` delivers its result.
    Run(Box<Job>),
    /// `open` or `create` of a regular file or a directory, run inline:
    /// the file, or the encoded error, and what it was opened for.
    Opened(Result<std::fs::File, Enc>, Access, String),
}

/// A call on a special file, ready to run off the program thread.
pub struct Job {
    pub method: String,
    pub path: String,
    pub to: Option<String>,
    /// Where the call acts, and where a `rename` moves to.
    pub place: Place,
    pub to_place: Option<Place>,
    pub payload: Option<Vec<u8>>,
    pub options: Option<abi::OpenOptions>,
    pub cwd: PathBuf,
    /// A durable run's call, which syncs what it changes
    /// (`super::durable`).
    pub durable: bool,
}

/// How a call runs: its deadline, whether a durable run makes it, and
/// for a durable `create_temp_dir`, the name its engine drew
/// (`super::temp::draw`).
#[derive(Clone, Default)]
pub struct How {
    pub deadline: Option<Instant>,
    pub durable: bool,
    pub temp_name: Option<PathBuf>,
}

impl Job {
    /// Runs the call on the blocking pool and gives its encoded result.
    ///
    /// Aborting drops only this future, which discards the result: the
    /// blocking thread cannot be cancelled, so it lingers until its I/O
    /// ends, such as a FIFO read until a writer arrives and closes. This
    /// is within the spec: a special file has no deadline guarantee
    /// beyond "other tasks run" (`std-fs.special-file.deadline`), and a
    /// cancelled write may have happened (`std-fs.cancel.write`).
    pub async fn run(self: Box<Self>) -> Done {
        if let Some(access) = self.access() {
            let path = self.path.clone();
            return match tokio::task::spawn_blocking(move || self.opened(None)).await {
                Ok(Some(opened)) => Done::Opened(opened, access, path),
                Ok(None) => Done::Opened(
                    Err(error_text("the open ran past a deadline")),
                    access,
                    path,
                ),
                Err(error) => Done::Opened(
                    Err(error_text(&format!("the open failed: {error}"))),
                    access,
                    path,
                ),
            };
        }
        match tokio::task::spawn_blocking(move || self.run_blocking()).await {
            Ok(encoded) => Done::Fs(encoded),
            Err(error) => Done::Fs(error_text(&format!("the file operation failed: {error}"))),
        }
    }

    /// The call, run on this thread, which waits for the file.
    #[must_use]
    pub fn run_blocking(self: Box<Self>) -> Enc {
        self.execute(None, None)
            .unwrap_or_else(|| error_text("the file operation ran past a deadline"))
    }

    fn copy(&self, deadline: Option<Instant>) -> Option<Enc> {
        let to = self.to_place.as_ref()?;
        let path = self.to.as_deref()?;
        let failed = |shown: &str, err: Failure| match err {
            Failure::Deadline => None,
            Failure::NotGranted => Some(not_granted_at(shown, &self.cwd, true)),
            err => Some(failure(shown, "copy", &self.path, &err)),
        };
        let source = match open(&self.place, false, false, deadline) {
            Ok(file) => cap_std::fs::File::from_std(file),
            Err(err) => return failed(&self.path, err),
        };
        let source_meta = match source.metadata() {
            Ok(metadata) if !metadata.is_dir() => metadata,
            Ok(_) => {
                return failed(
                    &self.path,
                    Failure::new("read", io::ErrorKind::IsADirectory.into()),
                );
            }
            Err(err) => return failed(&self.path, Failure::new("fstat", err)),
        };
        check_deadline(deadline).ok()?;
        let created = self.durable && super::durable::absent(to);
        let target = match to.open_copy_target() {
            Ok(file) => cap_std::fs::File::from_std(file),
            Err(err) => {
                let err = if to.metadata().is_ok_and(|st| st.dir) {
                    io::ErrorKind::IsADirectory.into()
                } else {
                    super::sandbox::below_a_file(to, err)
                };
                return failed(path, Failure::new("open", err));
            }
        };
        let target_meta = match target.metadata() {
            Ok(metadata) if !metadata.is_dir() => metadata,
            Ok(_) => {
                return failed(
                    path,
                    Failure::new("write", io::ErrorKind::IsADirectory.into()),
                );
            }
            Err(err) => return failed(path, Failure::new("fstat", err)),
        };
        // Compare opened identities before truncation: aliases and hard links
        // must not destroy the file they are copying from.
        if !same_file(&source_meta, &target_meta) {
            let mut source = source.into_std();
            let mut target = target.into_std();
            if let Err(err) = target
                .set_len(0)
                .and_then(|()| copy_bytes(&mut source, &mut target, source_meta.len()))
                .and_then(|()| source_meta.permissions().into_std(&target))
                .and_then(|permissions| target.set_permissions(permissions))
            {
                return failed(path, Failure::new("copy", err));
            }
            if self.durable {
                let synced = super::durable::file(&target, to.resolved()).and_then(|()| {
                    if created {
                        super::durable::holder(to)
                    } else {
                        Ok(())
                    }
                });
                if let Err(err) = synced {
                    return failed(path, err);
                }
            }
        }
        check_deadline(deadline).ok()?;
        Some(ok(()))
    }

    /// What `open` and `create` open a file for; `None` for a method that
    /// returns no file.
    fn access(&self) -> Option<Access> {
        match self.method.as_str() {
            "open" => Some(Access::Read),
            "create" => Some(Access::Write),
            "open_options" => self.options.as_ref().map(|options| Access::Options {
                read: options.read_access,
                write: options.write_access || options.append_access,
            }),
            _ => None,
        }
    }

    /// `open`: the file opened for reading, or the encoded error as
    /// `read_bytes` reports it; `create`: the file created or emptied and
    /// opened for writing, or the error as `write_bytes` reports it;
    /// `None` once the deadline passed.
    fn opened(&self, deadline: Option<Instant>) -> Option<Result<std::fs::File, Enc>> {
        let may_create = self.method == "create"
            || self
                .options
                .as_ref()
                .is_some_and(|o| o.create_file || o.create_new_file);
        let created = self.durable && may_create && super::durable::absent(&self.place);
        let opened = if let Some(options) = &self.options {
            check_deadline(deadline).and_then(|()| {
                let file = self.place.open_configured(options).map_err(|error| {
                    Failure::new("open", super::sandbox::below_a_file(&self.place, error))
                })?;
                check_deadline(deadline)?;
                if (options.write_access || options.append_access)
                    && file
                        .metadata()
                        .map_err(|error| Failure::new("fstat", error))?
                        .is_dir()
                {
                    return Err(Failure::new("open", io::ErrorKind::IsADirectory.into()));
                }
                Ok(file)
            })
        } else if self.method == "create" {
            open(&self.place, true, false, deadline)
        } else {
            open_read(&self.place, deadline).map(|(file, _)| file)
        };
        // A durable `open` that made the file syncs its directory, so the
        // name survives power loss with the bytes later written to it.
        let opened = opened.and_then(|file| {
            if created {
                super::durable::holder(&self.place)?;
            }
            Ok(file)
        });
        match opened {
            Ok(file) => Some(Ok(file)),
            Err(Failure::Deadline) => None,
            Err(Failure::NotGranted) => Some(Err(not_granted_at(&self.path, &self.cwd, true))),
            Err(err) => Some(Err(failure(&self.path, &self.method, &self.path, &err))),
        }
    }

    /// The encoded result, or `None` once the deadline passed.
    fn execute(&self, deadline: Option<Instant>, sandbox: Option<&Sandbox>) -> Option<Enc> {
        if self.method == "copy" {
            return self.copy(deadline);
        }
        let result = run(
            &self.method,
            &self.path,
            &self.place,
            self.to_place.as_ref(),
            self.payload.as_deref(),
            Env {
                cwd: &self.cwd,
                deadline,
                sandbox,
                durable: self.durable,
            },
        );
        if check_deadline(deadline).is_err() {
            return None;
        }
        match result {
            Ok(e) => Some(e),
            Err(Failure::Deadline) => None,
            Err(Failure::NotGranted) => Some(not_granted_at(
                self.to.as_deref().unwrap_or(&self.path),
                &self.cwd,
                !matches!(
                    self.method.as_str(),
                    "lstat"
                        | "read_link"
                        | "remove"
                        | "remove_file"
                        | "remove_dir"
                        | "create_dir"
                        | "rename"
                        | "hard_link"
                ),
            )),
            Err(err) => Some(failure(
                self.to.as_deref().unwrap_or(&self.path),
                &self.method,
                &self.path,
                &err,
            )),
        }
    }
}

/// Copies the rest of `source` to `target`, `len` the source's size when
/// it was opened. Linux's `io::copy` moves the bytes in the kernel
/// (`copy_file_range`); elsewhere it would read and write through an
/// 8 KiB stack buffer, 1,024 system calls for a 4 MiB file (#2745), so
/// `copy_chunks` moves them instead.
fn copy_bytes(source: &mut std::fs::File, target: &mut std::fs::File, len: u64) -> io::Result<()> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let _ = len;
        io::copy(source, target).map(|_| ())
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    {
        copy_chunks(source, target, len).map(|_| ())
    }
}

/// The largest chunk [`copy_chunks`] reads: macOS `copyfile(3)`, which
/// Node's `copyFileSync` calls, reads in the file system's I/O size,
/// 1 MiB on APFS.
#[cfg(any(
    feature = "testing",
    not(any(target_os = "linux", target_os = "android"))
))]
pub const COPY_CHUNK: usize = 1 << 20;

/// Copies the rest of `source` to `target` in chunks of `len`, the
/// source's expected size, between 8 KiB and [`COPY_CHUNK`], and gives the
/// bytes copied. Cost: O(len) bytes in O(len / `COPY_CHUNK` + 1) reads and
/// as many writes.
#[cfg(any(
    feature = "testing",
    not(any(target_os = "linux", target_os = "android"))
))]
pub fn copy_chunks<R: io::Read + ?Sized, W: io::Write + ?Sized>(
    source: &mut R,
    target: &mut W,
    len: u64,
) -> io::Result<u64> {
    use io::Write as _;
    let chunk = usize::try_from(len)
        .unwrap_or(COPY_CHUNK)
        .clamp(8 << 10, COPY_CHUNK);
    let mut writer = io::BufWriter::with_capacity(chunk, target);
    let copied = io::copy(source, &mut writer)?;
    writer.flush()?;
    Ok(copied)
}

/// Identity of opened files, including aliases across independently scoped grants.
fn same_file(left: &cap_std::fs::Metadata, right: &cap_std::fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use cap_std::fs::MetadataExt;
        left.dev() == right.dev() && left.ino() == right.ino()
    }
    #[cfg(windows)]
    {
        // Both values come from `File::metadata`, so the volume serial
        // number and file index are present.
        use cap_fs_ext::MetadataExt;
        left.dev() == right.dev() && left.ino() == right.ino()
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (left, right);
        false
    }
}

/// The error a `.start` that cannot offload returns.
pub(crate) fn not_run(error: &str) -> Enc {
    error_text(error)
}

fn error_text(text: &str) -> Enc {
    error(other(text))
}

/// Executes relative paths in the case's directory without changing the
/// process-wide working directory. Encoded paths and errors retain the
/// guest's original spelling, except a grant refusal names a changed
/// resolved target. Under a grant with scope entries, the call
/// acts under the handle of the granted directory that covers it
/// (`sandbox`). A regular file or a directory runs here;
/// anything else (a FIFO, a device, a named pipe) comes back as a `Job`.
pub fn start(
    key: &str,
    method: &str,
    bytes: &[u8],
    grants: &Grants,
    sandbox: &Sandbox,
    how: How,
    cwd: &Path,
) -> wasmtime::Result<Start> {
    let (deadline, durable) = (how.deadline, how.durable);
    check_deadline(deadline).map_err(|_| crate::host::Stop::TimeLimit)?;
    let mut d = Dec::new(bytes);
    if method == "create_temp_dir" {
        // A sole string argument uses the ABI's raw UTF-8 fast path.
        let prefix = std::str::from_utf8(bytes).map_err(|_| {
            crate::host::Stop::Contract("temporary-directory prefix is not UTF-8".into())
        })?;
        return super::temp::create(prefix, grants, sandbox, how, cwd);
    }
    let abi::Path(path) = Wire::dec(&mut d)?;
    if method == "symlink" {
        let abi::Path(link) = Wire::dec(&mut d)?;
        return Ok(Start::Ready(symlink(
            (&path, &link),
            key,
            grants,
            sandbox,
            cwd,
            durable,
        )));
    }
    if method == "canonicalize" {
        return Ok(Start::Ready(canonicalize(&path, key, grants, cwd)));
    }
    let readonly = if method == "set_readonly" {
        Some(bool::dec(&mut d)?)
    } else {
        None
    };
    let mode = if method == "set_permissions" {
        Some(u32::dec(&mut d)?)
    } else {
        None
    };
    let to = if matches!(method, "rename" | "copy" | "hard_link") {
        let abi::Path(to) = Wire::dec(&mut d)?;
        Some(to)
    } else {
        None
    };
    // Every argument decodes before the grant is checked, as on Node: a
    // payload is a `List[u8]` for `write_bytes` and `append_bytes`, a
    // `string`'s bytes for the others.
    let payload = if matches!(
        method,
        "write_bytes" | "write_text" | "append_text" | "append_bytes"
    ) {
        Some(Vec::<u8>::dec(&mut d)?)
    } else {
        None
    };
    let options = if method == "open_options" {
        Some(abi::OpenOptions::dec(&mut d)?)
    } else {
        None
    };
    let write_access = options.as_ref().is_some_and(|options| {
        options.write_access
            || options.append_access
            || options.truncate_file
            || options.create_file
            || options.create_new_file
    });
    let source_key = if method == "copy" || options.is_some() && !write_access {
        "FsRead"
    } else {
        key
    };
    if let Some(options) = &options {
        for resource in [
            options.read_access.then_some("FsRead"),
            write_access.then_some("FsWrite"),
        ]
        .into_iter()
        .flatten()
        {
            if !grants.covers_path(resource, Path::new(&path), cwd) {
                return Ok(Start::Ready(not_granted_at(&path, cwd, true)));
            }
        }
        let writable = options.write_access || options.append_access;
        let invalid = if !options.read_access && !writable {
            Some("OpenOptions requires read, write or append access")
        } else if !writable
            && (options.create_file || options.create_new_file || options.truncate_file)
        {
            Some("creating or truncating requires write or append access")
        } else if options.append_access && options.truncate_file && !options.create_new_file {
            Some("append and truncate require create_new")
        } else {
            None
        };
        if let Some(message) = invalid {
            return Ok(Start::Ready(error_text(message)));
        }
    }

    for (p, resource) in std::iter::once((&path, source_key)).chain(to.iter().map(|p| (p, key))) {
        if options.is_none() && !grants.covers_path(resource, Path::new(p), cwd) {
            return Ok(Start::Ready(not_granted_at(p, cwd, true)));
        }
    }
    // Reject NUL before OS access, after checking the grant.
    for (p, name) in std::iter::once((
        &path,
        if matches!(method, "rename" | "copy" | "hard_link") {
            "source path"
        } else {
            "path"
        },
    ))
    .chain(to.iter().map(|p| (p, "destination path")))
    {
        if p.contains('\0') {
            return Ok(Start::Ready(error_text(&format!(
                "{name} contains a NUL byte"
            ))));
        }
    }
    // `lstat`, `read_link`, `remove` and `rename` act on a final symbolic
    // link itself; `stat` follows it (std-fs.read.stat).
    let follow = !options
        .as_ref()
        .is_some_and(|options| options.create_new_file)
        && !matches!(
            method,
            "lstat"
                | "read_link"
                | "remove"
                | "remove_file"
                | "remove_dir"
                | "remove_dir_all"
                | "remove_temp_dir"
                | "create_dir"
                | "rename"
                | "hard_link"
        );
    let create = method == "create_dir_all";
    let place_of =
        |p: &str, resource: &str| sandbox.place(grants, resource, &at(cwd, p), follow, create);
    let Some(mut place) = place_of(&path, source_key) else {
        return Ok(Start::Ready(not_granted_at(&path, cwd, follow)));
    };
    if options.as_ref().is_some_and(|options| options.read_access) && write_access {
        let Some(read_place) = place_of(&path, "FsRead") else {
            return Ok(Start::Ready(not_granted_at(&path, cwd, follow)));
        };
        place = place.intersect(read_place);
    }
    let to_place = match &to {
        Some(p) => match place_of(p, key) {
            Some(place) => Some(place),
            None => return Ok(Start::Ready(not_granted_at(p, cwd, follow))),
        },
        None => None,
    };
    if let Some(readonly) = readonly {
        return Ok(Start::Ready(match place.set_readonly(readonly) {
            Ok(()) => ok(()),
            Err(err) => failure(&path, method, &path, &Failure::new("chmod", err)),
        }));
    }
    if let Some(mode) = mode {
        return Ok(Start::Ready(match place.set_permissions(mode) {
            Ok(()) => ok(()),
            Err(err) => failure(&path, method, &path, &Failure::new("chmod", err)),
        }));
    }
    if matches!(method, "remove_dir_all" | "remove_temp_dir") {
        sandbox.forget(&place);
        let result = if method == "remove_temp_dir" {
            place.remove_temp_dir()
        } else {
            place.remove_dir_all()
        };
        let result = result
            .map_err(|error| Failure::new("rmdir", error))
            .and_then(|()| {
                if durable {
                    super::durable::holder(&place)
                } else {
                    Ok(())
                }
            });
        let encoded = match result {
            Ok(()) => ok(()),
            Err(error) => failure(&path, method, &path, &error),
        };
        return Ok(Start::Ready(encoded));
    }
    let special = (OPENING.contains(&method) || method == "copy") && place.is_special()
        || method == "copy" && to_place.as_ref().is_some_and(Place::is_special);
    let job = Job {
        method: method.to_owned(),
        path,
        to,
        place,
        to_place,
        payload,
        options,
        cwd: cwd.to_owned(),
        durable,
    };
    if special {
        return Ok(Start::Run(Box::new(job)));
    }
    if let Some(access) = job.access() {
        return match job.opened(deadline) {
            Some(opened) => Ok(Start::Opened(opened, access, job.path)),
            None => Err(crate::host::Stop::TimeLimit.into()),
        };
    }
    match job.execute(deadline, Some(sandbox)) {
        Some(encoded) => Ok(Start::Ready(encoded)),
        None => Err(crate::host::Stop::TimeLimit.into()),
    }
}

/// `symlink(target, link)` (std-fs.write.symlink): the grant covers the
/// link, never the target, which need not exist; the link is made at its
/// own place, its parent resolved and its name not followed, so a link
/// already there is `AlreadyExists`.
fn symlink(
    (target, link): (&str, &str),
    key: &str,
    grants: &Grants,
    sandbox: &Sandbox,
    cwd: &Path,
    durable: bool,
) -> Enc {
    if !grants.covers_path(key, Path::new(link), cwd) {
        return not_granted_at(link, cwd, false);
    }
    if target.contains('\0') || link.contains('\0') {
        return error_text("a symlink path contains a NUL byte");
    }
    let Some(place) = sandbox.place(grants, key, &at(cwd, link), false, false) else {
        return not_granted_at(link, cwd, false);
    };
    let made = place
        .symlink(Path::new(target))
        .map_err(|err| Failure::new("symlink", err))
        .and_then(|()| {
            if durable {
                super::durable::holder(&place)
            } else {
                Ok(())
            }
        });
    match made {
        Ok(()) => ok(()),
        Err(err) => failure(link, "symlink", link, &err),
    }
}

/// `canonicalize(path)` (std-fs.read.canonicalize): the OS's realpath of
/// the grant-checked path, which the grant must cover too, so a link that
/// moved out of the grant after the check is `NotGranted` all the same.
/// On Windows the path has no `\\?\` prefix at any length, as Node's
/// `realpathSync.native` returns it.
fn canonicalize(path: &str, key: &str, grants: &Grants, cwd: &Path) -> Enc {
    if path.contains('\0') {
        return error_text("path contains a NUL byte");
    }
    match hd_run::canonicalize(at(cwd, path)) {
        Ok(real) => {
            if grants.covers_path(key, &real, cwd) {
                ok(abi::Path(real.to_string_lossy().into_owned()))
            } else {
                not_granted_at(path, cwd, true)
            }
        }
        Err(err) => failure(path, "realpath", path, &Failure::new("realpath", err)),
    }
}

/// `start` for a test that waits for a special file on its own thread.
#[cfg(feature = "testing")]
pub fn call_until_at(
    key: &str,
    method: &str,
    bytes: &[u8],
    grants: &Grants,
    deadline: Option<Instant>,
    cwd: &Path,
) -> wasmtime::Result<Enc> {
    let sandbox = Sandbox::default();
    Ok(
        match start(
            key,
            method,
            bytes,
            grants,
            &sandbox,
            How {
                deadline,
                ..How::default()
            },
            cwd,
        )? {
            Start::Ready(encoded) | Start::Opened(Err(encoded), ..) => encoded,
            // The direct API test wrapper retains no resource, as for File.
            Start::Temporary(directory) => ok(crate::abi::Path(
                directory.path.to_string_lossy().into_owned(),
            )),
            // A test's call registers no handle: the file closes here.
            Start::Opened(Ok(_), ..) => ok(crate::codec::Handle(0)),
            Start::Run(job) => job.run_blocking(),
        },
    )
}

#[cfg(feature = "testing")]
pub fn call_until(
    key: &str,
    method: &str,
    bytes: &[u8],
    grants: &Grants,
    deadline: Option<Instant>,
) -> wasmtime::Result<Enc> {
    let cwd = std::env::current_dir().map_err(|e| crate::host::Stop::Internal(e.to_string()))?;
    call_until_at(key, method, bytes, grants, deadline, &cwd)
}

#[cfg(feature = "testing")]
pub fn call(key: &str, method: &str, bytes: &[u8], grants: &Grants) -> wasmtime::Result<Enc> {
    call_until(key, method, bytes, grants, None)
}

pub enum Failure {
    Deadline,
    System {
        error: io::Error,
        syscall: &'static str,
        // Recursive mkdir can fail while creating an ancestor. Node's Other
        // message names that ancestor, while typed errors name the input path.
        path: Option<String>,
    },
    Message(String),
    /// The path would leave the granted directory that covers it
    /// (`sandbox`): `NotGranted`.
    NotGranted,
}

impl Failure {
    #[must_use]
    pub fn new(syscall: &'static str, error: io::Error) -> Self {
        if is_escape(&error) {
            return Self::NotGranted;
        }
        Self::System {
            error,
            syscall,
            path: None,
        }
    }
}

pub(crate) fn check_deadline(deadline: Option<Instant>) -> Result<(), Failure> {
    if deadline.is_some_and(|limit| Instant::now() >= limit) {
        Err(Failure::Deadline)
    } else {
        Ok(())
    }
}

// Runner-owned snapshots and regressions use the same file operations as
// guest filesystem calls, but retain ordinary Rust I/O errors. A special
// file (a FIFO, say) waits on a thread of its own, and the deadline cuts
// the wait: the thread lingers until its I/O ends
// (`std-fs.special-file.deadline`).
pub(crate) fn read_file_until(path: &Path, deadline: Option<Instant>) -> io::Result<Vec<u8>> {
    let place = Place::Ambient(path.to_owned());
    bounded(path, deadline, move || read(&place, None)).map_err(file_failure)
}

pub(crate) fn write_file_until(
    path: &Path,
    bytes: &[u8],
    deadline: Option<Instant>,
) -> io::Result<()> {
    let (place, bytes) = (Place::Ambient(path.to_owned()), bytes.to_vec());
    let result = bounded(path, deadline, move || {
        let mut file = open(&place, true, false, None)?;
        write(&mut file, &bytes, None)
    });
    result.map_err(file_failure)
}

fn bounded<T: Send + 'static>(
    path: &Path,
    deadline: Option<Instant>,
    work: impl FnOnce() -> Result<T, Failure> + Send + 'static,
) -> Result<T, Failure> {
    check_deadline(deadline)?;
    let Some(limit) = deadline.filter(|_| Place::Ambient(path.to_owned()).is_special()) else {
        let result = work()?;
        check_deadline(deadline)?;
        return Ok(result);
    };
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = send.send(work());
    });
    match receive.recv_timeout(limit.saturating_duration_since(Instant::now())) {
        Ok(result) => result,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Err(Failure::Deadline),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            Err(Failure::Message("the file operation failed".into()))
        }
    }
}

fn file_failure(failure: Failure) -> io::Error {
    match failure {
        Failure::Deadline => io::Error::new(io::ErrorKind::TimedOut, messages::TIME_LIMIT),
        Failure::System { error, .. } => error,
        Failure::Message(message) => io::Error::other(message),
        Failure::NotGranted => io::ErrorKind::PermissionDenied.into(),
    }
}

/// The `Entry` of `path`, whose metadata is `st`.
pub(crate) fn entry(path: &str, st: &Stat) -> Entry {
    let name = std::path::Path::new(path)
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    named_entry(path, name, st)
}

/// A directory listing supplies the OS name directly rather than parsing its path.
pub(crate) fn named_entry(path: &str, name: String, st: &Stat) -> Entry {
    Entry {
        path: abi::Path(path.to_owned()),
        kind: st.kind.clone(),
        size: if st.dir { 0 } else { st.len },
        modified: st
            .modified
            .map(|(seconds, nanos)| abi::Timestamp { seconds, nanos }),
        accessed: st
            .accessed
            .map(|(seconds, nanos)| abi::Timestamp { seconds, nanos }),
        created: st
            .created
            .map(|(seconds, nanos)| abi::Timestamp { seconds, nanos }),
        readonly: st.readonly,
        changed: st
            .changed
            .map(|(seconds, nanos)| abi::Timestamp { seconds, nanos }),
        mode: Some(st.mode),
        name,
        file_id: st
            .file_id
            .map(|(volume, index)| abi::FileId { volume, index }),
    }
}

/// A method's result: `.Ok(value)`.
pub(crate) fn ok<T: Wire>(value: T) -> Enc {
    encode(&Ok::<T, FsError>(value))
}

/// The most bytes that an entry takes besides its path and its name: eight
/// flags and lengths, its size, its mode, its two identities, and four times.
const ENTRY: usize = 40 + 10 + 5 + 20 + 4 * 16;

/// The most bytes that `entry` takes. How many a time takes follows its value,
/// so a buffer that starts smaller grows in one run and not in the next.
pub(crate) fn room(entry: &Entry) -> usize {
    ENTRY + entry.path.0.len() + entry.name.len()
}

/// [`ok`], in a buffer with room for `room` bytes.
pub(crate) fn ok_in<T: Wire>(value: T, room: usize) -> Enc {
    encode_in(&Ok::<T, FsError>(value), room)
}

/// A method's result: `.Err(error)`.
pub(crate) fn error(error: FsError) -> Enc {
    encode(&Err::<(), _>(error))
}

fn not_granted(path: &str) -> Enc {
    error(FsError::NotGranted {
        path: abi::Path(path.to_owned()),
    })
}

fn not_granted_at(path: &str, cwd: &Path, follow: bool) -> Enc {
    not_granted(&hd_run::refused_path(Path::new(path), cwd, follow))
}

fn other(message: &str) -> FsError {
    FsError::Other {
        message: message.to_owned(),
    }
}

#[must_use]
pub fn failure(path: &str, method: &str, from: &str, failure: &Failure) -> Enc {
    let (err, syscall, error_path) = match failure {
        Failure::Deadline => unreachable!("a deadline is a host stop, not an Fs error"),
        Failure::Message(message) => return error(other(message)),
        Failure::NotGranted => return not_granted(path),
        Failure::System {
            error,
            syscall,
            path,
        } => (error, *syscall, path),
    };
    let typed = abi::Path(path.to_owned());
    match crate::runtime::native_io::error_kind(err) {
        io::ErrorKind::NotFound => return error(FsError::NotFound { path: typed }),
        io::ErrorKind::PermissionDenied => {
            return error(FsError::PermissionDenied { path: typed });
        }
        io::ErrorKind::AlreadyExists => return error(FsError::AlreadyExists { path: typed }),
        io::ErrorKind::NotADirectory => return error(FsError::NotADirectory { path: typed }),
        io::ErrorKind::IsADirectory => return error(FsError::IsADirectory { path: typed }),
        _ => {}
    }
    let path = error_path.as_deref().unwrap_or(path);
    let paths = if method == "rename" {
        format!("{from:?} -> {path:?}")
    } else {
        format!("{path:?}")
    };
    error(other(&format!("{syscall} {paths}: {err}")))
}
