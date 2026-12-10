//! Tier 1's recovery (`docs/compiler/durable-runs.md`, "The
//! Engine Is Orthogonal To The Host" and "The File Check"): the probes an intent records, and
//! [`decide`], which settles a call that has an intent and no result.
//!
//! The engine reads what a decision needs from the request, or probes it
//! through the host's ordinary imports ([`Probe`]) with the runtime's
//! authority. Requests, replies and probes are in the boundary's encoding
//! and decode with `hd_host_abi::wire`, the codec the hosts use. A check
//! reports a call done only when the state proves its effect, and never
//! guesses: an identity is the device and inode on Unix, the volume
//! serial and file index on Windows, and an entry without one proves
//! nothing.
//!
//! Cost: a probe is one host call per path the call names. A decision
//! decodes the request and probes once; an append's check reads the
//! file, O(its size).

use std::io;
use std::time::{Duration, SystemTime};

use hd_host_abi::wire::types::{
    Entry, EntryKind, FsError, HOLDS_HANDLE, Method, NetError, Path, ProcessError, Timestamp,
    WireRequest,
};
use hd_host_abi::wire::{Dec, DecodeError, Decoded, Wire, encode};
use hd_host_abi::{Codec, HANDLES, HostMethod, Scalar, TABLE};

/// The host's ordinary imports, as the engine calls them with the
/// runtime's authority, not the program's grants. The guest never sees
/// these calls or their replies.
pub trait Probe {
    /// Calls the import `module` `name` with `args`, its exchange-buffer
    /// argument bytes, and waits for its result bytes.
    ///
    /// # Errors
    /// The host offers no such probe, or the call failed.
    fn probe(&mut self, module: &str, name: &str, args: &[u8]) -> io::Result<Vec<u8>>;
}

/// A call a resume must settle: an intent with no result.
#[derive(Clone, Copy, Debug)]
pub struct Unsettled<'a> {
    pub module: &'a str,
    pub name: &'a str,
    pub request: &'a [u8],
    pub probes: Option<&'a [u8]>,
}

/// What the resume does with an unsettled call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Dispatch its request again under the same op.
    Resend,
    /// Deliver this reply, in the boundary's encoding: the call is done.
    Deliver(Vec<u8>),
    /// Deliver this reply, the call's domain error.
    Fail(Vec<u8>),
    /// The call made a live resource, which a resume cannot rebuild: the
    /// next call on it returns its domain's error.
    Lost,
}

/// A method of the ABI by its import, `.start` and `.finish` stripped.
fn method(module: &str, name: &str) -> Option<&'static HostMethod> {
    let key = module.strip_prefix("hd:")?;
    let name = name
        .strip_suffix(".start")
        .or_else(|| name.strip_suffix(".finish"))
        .unwrap_or(name);
    TABLE
        .iter()
        .chain(HANDLES)
        .filter(|t| t.key == key)
        .flat_map(|t| t.methods)
        .find(|m| m.name == name)
}

/// The exchange-buffer bytes of a request: after its scalar parameters.
fn args<'a>(method: &HostMethod, request: &'a [u8]) -> Option<&'a [u8]> {
    let mut at = 0;
    for param in method.params {
        match param {
            Codec::Scalar(Scalar::F64) => at += 8,
            Codec::Scalar(_) => {
                hd_base::leb::get(request, &mut at, 64)?;
            }
            Codec::Void | Codec::Buffer(_) => {}
        }
    }
    request.get(at..)
}

/// Whether a call's result holds a host handle.
fn returns_handle(method: &HostMethod) -> bool {
    let Codec::Buffer(result) = method.result else {
        return false;
    };
    result
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .any(|word| HOLDS_HANDLE.contains(&word))
}

/// The tags a reply of type `ty` carries before its handle, and the
/// handle's std type: `T` is a handle type, `T?` and `Result[T, E]` lead
/// to one through `.Some` (1) and `.Ok` (0). `None` for any other shape,
/// which no handle-making call returns (`a_made_handle_is_found_in_every_result_that_holds_one`).
fn handle_path(ty: &str) -> Option<(Vec<u64>, &'static str)> {
    if let Some(name) = HOLDS_HANDLE.iter().find(|h| **h == ty) {
        return Some((Vec::new(), name));
    }
    let (tag, inner) = if let Some(inner) = ty.strip_suffix('?') {
        (1, inner)
    } else {
        let args = ty.strip_prefix("Result[")?.strip_suffix(']')?;
        // `.Ok`'s type ends at the first comma outside brackets.
        let mut depth = 0usize;
        let end = args.char_indices().find_map(|(at, c)| {
            match c {
                '[' | '(' => depth += 1,
                ']' | ')' => depth = depth.saturating_sub(1),
                ',' if depth == 0 => return Some(at),
                _ => {}
            }
            None
        })?;
        (0, args[..end].trim())
    };
    let (mut tags, name) = handle_path(inner)?;
    tags.insert(0, tag);
    Some((tags, name))
}

/// The host handle a completed call made: its std type (a
/// [`HOLDS_HANDLE`] name) and number, read from `payload`, its result's
/// bytes. `None` when the call makes no handle, or its result holds none
/// (an error, `.None`).
#[must_use]
pub fn made_handle(module: &str, name: &str, payload: &[u8]) -> Option<(&'static str, u64)> {
    let method = method(module, name).filter(|m| returns_handle(m))?;
    let Codec::Buffer(result) = method.result else {
        return None;
    };
    let (tags, ty) = handle_path(result)?;
    let mut d = Dec::new(payload);
    for tag in tags {
        if d.leb().ok()? != tag {
            return None;
        }
    }
    Some((ty, d.leb().ok()?))
}

/// Whether an HTTP request may be sent again: an idempotent method by
/// RFC 9110 §9.2.2 (`GET`, `HEAD`, `OPTIONS`, `TRACE`, `PUT`, `DELETE`),
/// or an `Idempotency-Key` header. `None` when `request` is not an
/// `Http.send` request.
#[must_use]
pub fn idempotent(module: &str, name: &str, request: &[u8]) -> Option<bool> {
    let method = method(module, name).filter(|m| m.name.ends_with("send"))?;
    if method.params.last() != Some(&Codec::Buffer("WireRequest")) {
        return None;
    }
    let request = WireRequest::dec(&mut Dec::new(args(method, request)?)).ok()?;
    let by_method = match &request.method {
        Method::Get | Method::Head | Method::Options | Method::Put | Method::Delete => true,
        Method::Post | Method::Patch => false,
        Method::Other { name } => name == "TRACE",
    };
    let keyed = request
        .headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("idempotency-key"));
    Some(by_method || keyed)
}

/// The `FsWrite` calls the file check covers.
const CHECKED: [&str; 12] = [
    "append_text",
    "append_bytes",
    "rename",
    "remove_file",
    "remove_dir",
    "remove",
    "remove_dir_all",
    "remove_temp_dir",
    "create_dir",
    "create_temp_dir",
    "hard_link",
    "symlink",
];

/// What a file check needs of a call, decoded from its request.
#[derive(Debug)]
enum Check {
    Append {
        path: String,
        data: Vec<u8>,
    },
    Rename {
        from: String,
        to: String,
    },
    Remove {
        path: String,
    },
    RemoveAll {
        path: String,
    },
    CreateDir {
        path: String,
    },
    /// The name is not in the request: the host draws it for the engine
    /// before the call ([`TEMP_NAME`]), and the intent records it.
    CreateTempDir {
        prefix: String,
    },
    HardLink {
        from: String,
        to: String,
    },
    Symlink {
        target: String,
        link: String,
    },
}

impl Check {
    /// The check of a call, when the file check covers it; a request that
    /// does not decode is `Some(Err)`.
    fn of(module: &str, name: &str, request: &[u8]) -> Option<Decoded<Check>> {
        let base = name.strip_suffix(".start").unwrap_or(name);
        if module != "hd:FsWrite" || !CHECKED.contains(&base) {
            return None;
        }
        let args = method(module, base).and_then(|m| args(m, request));
        Some(args.map_or(Err(DecodeError), |args| {
            if base == "create_temp_dir" {
                // A sole string argument is its raw UTF-8 bytes.
                return std::str::from_utf8(args)
                    .map(|prefix| Check::CreateTempDir {
                        prefix: prefix.to_owned(),
                    })
                    .map_err(|_| DecodeError);
            }
            Check::decode(base, &mut Dec::new(args))
        }))
    }

    fn decode(base: &str, d: &mut Dec<'_>) -> Decoded<Check> {
        let path = |d: &mut Dec<'_>| Path::dec(d).map(|Path(p)| p);
        Ok(match base {
            "append_text" | "append_bytes" => Check::Append {
                path: path(d)?,
                data: Vec::<u8>::dec(d)?,
            },
            "rename" => Check::Rename {
                from: path(d)?,
                to: path(d)?,
            },
            "remove_file" | "remove_dir" | "remove" => Check::Remove { path: path(d)? },
            "remove_dir_all" | "remove_temp_dir" => Check::RemoveAll { path: path(d)? },
            "create_dir" => Check::CreateDir { path: path(d)? },
            "hard_link" => Check::HardLink {
                from: path(d)?,
                to: path(d)?,
            },
            "symlink" => Check::Symlink {
                target: path(d)?,
                link: path(d)?,
            },
            _ => unreachable!("ruled out: `of` decodes a `create_temp_dir`"),
        })
    }

    /// The paths whose state the intent records, in order.
    fn paths(&self) -> Vec<&str> {
        match self {
            Check::Append { path, .. }
            | Check::Remove { path }
            | Check::RemoveAll { path }
            | Check::CreateDir { path } => vec![path],
            Check::Rename { from, to } | Check::HardLink { from, to } => vec![from, to],
            Check::Symlink { link, .. } => vec![link],
            Check::CreateTempDir { .. } => Vec::new(),
        }
    }
}

/// A path's state, by `lstat`: absent, an entry, or unknown (an error
/// other than absence).
#[derive(Clone, Debug, PartialEq, Eq)]
enum State {
    Absent,
    Present(Box<Entry>),
    Unknown,
}

type Lstat = Result<Option<Entry>, FsError>;

impl State {
    fn of(lstat: Lstat) -> State {
        match lstat {
            Ok(None) | Err(FsError::NotFound { .. }) => State::Absent,
            Ok(Some(entry)) => State::Present(Box::new(entry)),
            Err(_) => State::Unknown,
        }
    }

    /// The entry, when it has an identity.
    fn identified(&self) -> Option<&Entry> {
        match self {
            State::Present(entry) if entry.file_id.is_some() => Some(entry),
            _ => None,
        }
    }

    /// Whether `self` and `now` are one state: both absent, or the same
    /// identity. An entry without an identity is never the same.
    fn same(&self, now: &State) -> bool {
        match (self, now) {
            (State::Absent, State::Absent) => true,
            _ => matches!(
                (self.identified(), now.identified()),
                (Some(a), Some(b)) if a.file_id == b.file_id
            ),
        }
    }

    fn absent(&self) -> bool {
        *self == State::Absent
    }
}

fn lstat(probe: &mut dyn Probe, path: &str) -> io::Result<Lstat> {
    let reply = probe.probe("hd:FsRead", "lstat", encode(&Path(path.to_owned())).done())?;
    Lstat::dec(&mut Dec::new(&reply)).map_err(io::Error::other)
}

/// A sleep's duration in nanoseconds, from its request.
fn sleep(module: &str, name: &str, request: &[u8]) -> Option<i64> {
    let base = name.strip_suffix(".start").unwrap_or(name);
    if !matches!(
        (module, base),
        ("hd:Clock", "sleep") | ("hd:HttpServer", "Clock.sleep")
    ) {
        return None;
    }
    let bits = hd_base::leb::get(request, &mut 0, 64)?;
    #[expect(clippy::cast_possible_wrap, reason = "an i64's two's complement bits")]
    Some(bits as i64)
}

/// `at` as a `Timestamp` from the Unix epoch; a deadline is never before
/// it.
fn timestamp(at: SystemTime) -> Timestamp {
    let since = at
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    Timestamp {
        seconds: i64::try_from(since.as_secs()).unwrap_or(i64::MAX),
        nanos: since.subsec_nanos(),
    }
}

fn system_time(t: &Timestamp) -> Option<SystemTime> {
    let since = Duration::new(u64::try_from(t.seconds).ok()?, t.nanos);
    SystemTime::UNIX_EPOCH.checked_add(since)
}

/// What remains of an unsettled sleep at `now`, in nanoseconds: the
/// deadline its intent recorded, less `now`, and 0 once it has passed. A
/// resume sets the timer again for this, not for the request's duration.
/// `None` when `call` is not a sleep with a recorded deadline.
#[must_use]
pub fn sleep_remaining(call: &Unsettled<'_>, now: SystemTime) -> Option<i64> {
    sleep(call.module, call.name, call.request)?;
    let deadline = Timestamp::dec(&mut Dec::new(call.probes?)).ok()?;
    let left = system_time(&deadline)?
        .duration_since(now)
        .unwrap_or_default();
    Some(i64::try_from(left.as_nanos()).unwrap_or(i64::MAX))
}

/// The probes of a call's intent. For a call the file check covers, the
/// `lstat` of each path it names, as `List[Result[Entry?, FsError]]`.
/// For a sleep, its absolute deadline on the wall clock `wall`, a
/// `Timestamp`, which a resume in another process can still read. `None`
/// for any other call.
///
/// # Errors
/// A probe failed.
pub fn probes(
    module: &str,
    name: &str,
    request: &[u8],
    wall: SystemTime,
    probe: &mut dyn Probe,
) -> io::Result<Option<Vec<u8>>> {
    if let Some(nanos) = sleep(module, name, request) {
        let span = Duration::from_nanos(u64::try_from(nanos).unwrap_or(0));
        let deadline = wall.checked_add(span).unwrap_or(wall);
        return Ok(Some(encode(&timestamp(deadline)).into_bytes()));
    }
    let Some(Ok(check)) = Check::of(module, name, request) else {
        return Ok(None);
    };
    if let Check::CreateTempDir { prefix } = &check {
        let drawn = temp_name(probe, prefix, None)?;
        let state = lstat(probe, &drawn)?;
        return Ok(Some(encode(&(Path(drawn), state)).into_bytes()));
    }
    if check.paths().is_empty() {
        return Ok(None);
    }
    let states = check
        .paths()
        .into_iter()
        .map(|path| lstat(probe, path))
        .collect::<io::Result<Vec<Lstat>>>()?;
    Ok(Some(encode(&states).into_bytes()))
}

/// The `.finish` reply of a lost call `module` `name`, a `.start` whose
/// result would hold a handle the resumed run cannot rebuild: its
/// domain's error, as "Resume" of `docs/compiler/durable-runs.md` has it (`NetError.Closed`; `FsError` and
/// `ProcessError` have no closed variant, so `Other` says what was lost),
/// or no value for an optional result. `None` when the result has no
/// error to give, so the call is sent again.
#[must_use]
pub fn lost_reply(module: &str, name: &str) -> Option<Vec<u8>> {
    let method = method(module, name)?;
    let Codec::Buffer(result) = method.result else {
        return None;
    };
    let base = name.strip_suffix(".start").unwrap_or(name);
    let message = || format!("the durable run stopped while `{base}` ran; its handle is lost");
    let payload = if result.ends_with('?') {
        encode(&None::<()>).into_bytes()
    } else if result.ends_with(", FsError]") {
        encode(&Err::<(), _>(FsError::Other { message: message() })).into_bytes()
    } else if result.ends_with(", NetError]") {
        encode(&Err::<(), _>(NetError::Closed)).into_bytes()
    } else if result.ends_with(", ProcessError]") {
        encode(&Err::<(), _>(ProcessError::Other { message: message() })).into_bytes()
    } else {
        return None;
    };
    Some(reply(base, &payload))
}

/// A reply of `payload` to the call `name`: a ready `.start`'s status 0
/// and length, or a call's length, then the bytes.
pub(super) fn reply(name: &str, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    if name
        .rsplit_once('.')
        .is_some_and(|(_, part)| part == "start")
    {
        hd_base::leb::put(&mut out, 0);
    }
    hd_base::leb::put(&mut out, payload.len() as u64);
    out.extend_from_slice(payload);
    out
}

fn done(name: &str) -> Decision {
    Decision::Deliver(reply(name, encode(&Ok::<(), FsError>(())).done()))
}

/// The call's `FsError.Other` with `message`.
fn fail(name: &str, message: String) -> Decision {
    let error = FsError::Other { message };
    Decision::Fail(reply(name, encode(&Err::<(), _>(error)).done()))
}

/// `FsError.Other` naming `path`, which another writer changed.
fn changed(name: &str, path: &str) -> Decision {
    fail(
        name,
        format!("{path} changed while the durable run was stopped"),
    )
}

/// `FsError.Other`: nothing recorded proves whether the call ran.
fn unknown(name: &str) -> Decision {
    let base = name.strip_suffix(".start").unwrap_or(name);
    fail(
        name,
        format!("the durable run cannot tell whether `{base}` ran before it stopped"),
    )
}

/// Tier 1's decision for `call`, by the table of `docs/compiler/durable-runs.md`: the file check
/// for the `FsWrite` calls it covers, `Lost` for a call whose result
/// holds a handle, and `Resend` for any other call, std's or a
/// package's. A sleep is `Resend` too, for what remains of its recorded
/// deadline ([`sleep_remaining`]).
///
/// # Errors
/// A probe failed.
pub fn decide(call: &Unsettled<'_>, probe: &mut dyn Probe) -> io::Result<Decision> {
    if let Some(check) = Check::of(call.module, call.name, call.request) {
        let Ok(check) = check else {
            return Ok(unknown(call.name));
        };
        return file_check(call, &check, probe);
    }
    Ok(match method(call.module, call.name) {
        Some(method) if returns_handle(method) => Decision::Lost,
        _ => Decision::Resend,
    })
}

/// The file check of "The file check": done, untouched, or changed.
fn file_check(call: &Unsettled<'_>, check: &Check, probe: &mut dyn Probe) -> io::Result<Decision> {
    let name = call.name;
    if let Check::CreateTempDir { prefix } = check {
        return temp_check(call, prefix, probe);
    }
    let paths = check.paths();
    let Some(was) = call
        .probes
        .and_then(|p| Vec::<Lstat>::dec(&mut Dec::new(p)).ok())
        .filter(|was| was.len() == paths.len())
    else {
        // No record of the state before, as for a temporary directory,
        // whose name the host draws: nothing proves either way.
        return Ok(unknown(name));
    };
    let was: Vec<State> = was.into_iter().map(State::of).collect();
    let now = paths
        .iter()
        .map(|path| lstat(probe, path).map(State::of))
        .collect::<io::Result<Vec<State>>>()?;
    let first = paths.first().copied().unwrap_or_default();
    Ok(match check {
        Check::Append { path, data } => {
            if data.is_empty() {
                return Ok(Decision::Resend);
            }
            append(name, path, data, &was[0], &now[0], probe)?
        }
        Check::Rename { .. } => {
            let moved = matches!(
                (was[0].identified(), now[1].identified()),
                (Some(a), Some(b)) if a.file_id == b.file_id
            );
            if now[0].absent() && moved {
                done(name)
            } else if was[0].same(&now[0]) && was[1].same(&now[1]) {
                Decision::Resend
            } else {
                changed(name, first)
            }
        }
        Check::Remove { .. } => {
            if matches!(was[0], State::Present(_)) && now[0].absent() {
                done(name)
            } else if was[0].same(&now[0]) {
                Decision::Resend
            } else {
                changed(name, first)
            }
        }
        Check::RemoveAll { .. } => {
            let present = matches!(was[0], State::Present(_));
            if present && now[0].absent() {
                done(name)
            } else if was[0].same(&now[0]) || present {
                // Absent as recorded, or anything left: sending again
                // removes the rest.
                Decision::Resend
            } else {
                changed(name, first)
            }
        }
        Check::CreateDir { .. } => {
            let directory = matches!(&now[0], State::Present(e) if e.kind == EntryKind::Directory);
            if was[0].absent() && directory {
                done(name)
            } else if was[0].same(&now[0]) {
                Decision::Resend
            } else {
                changed(name, first)
            }
        }
        Check::CreateTempDir { .. } => unreachable!("ruled out: checked above"),
        Check::HardLink { .. } => {
            let linked = matches!(
                (was[0].identified(), now[1].identified()),
                (Some(a), Some(b)) if a.file_id == b.file_id
            );
            if was[1].absent() && linked {
                done(name)
            } else if was[0].same(&now[0]) && was[1].same(&now[1]) {
                Decision::Resend
            } else {
                changed(name, paths[1])
            }
        }
        Check::Symlink { target, link } => {
            let is_link = matches!(&now[0], State::Present(e) if e.kind == EntryKind::Symlink);
            if was[0].absent() && is_link && read_link(probe, link)?.as_deref() == Some(target) {
                done(name)
            } else if was[0].same(&now[0]) {
                Decision::Resend
            } else {
                changed(name, link)
            }
        }
    })
}

/// The probe that draws the name of the host's next `create_temp_dir`
/// with a prefix, under its temporary root, or reserves a recorded one
/// for it: args `(prefix, Path?)`, reply the `Path`. The host makes that
/// directory, and no other, at its next such call, so the intent can
/// record the name before the call runs, and a resend makes the same
/// one.
pub const TEMP_NAME: &str = "create_temp_dir.name";

/// The name `probe`'s host makes at its next `create_temp_dir` with
/// `prefix`: `name` itself, or a fresh one it draws.
fn temp_name(probe: &mut dyn Probe, prefix: &str, name: Option<&str>) -> io::Result<String> {
    let args = encode(&(prefix.to_owned(), name.map(|n| Path(n.to_owned()))));
    let reply = probe.probe("hd:FsWrite", TEMP_NAME, args.done())?;
    let Path(drawn) = Path::dec(&mut Dec::new(&reply)).map_err(io::Error::other)?;
    Ok(drawn)
}

/// A `create_temp_dir` whose name the intent recorded: done when that
/// absent path is a directory now, which the program then owns;
/// untouched when it is still absent, and sent again with that name;
/// changed otherwise.
fn temp_check(call: &Unsettled<'_>, prefix: &str, probe: &mut dyn Probe) -> io::Result<Decision> {
    let name = call.name;
    let Some((Path(path), was)) = call
        .probes
        .and_then(|p| <(Path, Lstat)>::dec(&mut Dec::new(p)).ok())
    else {
        return Ok(unknown(name));
    };
    let (was, now) = (State::of(was), State::of(lstat(probe, &path)?));
    Ok(if !was.absent() {
        changed(name, &path)
    } else if matches!(&now, State::Present(e) if e.kind == EntryKind::Directory) {
        Decision::Deliver(reply(name, encode(&Ok::<Path, FsError>(Path(path))).done()))
    } else if now.absent() {
        temp_name(probe, prefix, Some(&path))?;
        Decision::Resend
    } else {
        changed(name, &path)
    })
}

/// An append of `data` to `path`: done when the same file holds `data`
/// right after its recorded length, or, recorded absent, holds exactly
/// `data`; untouched when it is as recorded.
fn append(
    name: &str,
    path: &str,
    data: &[u8],
    was: &State,
    now: &State,
    probe: &mut dyn Probe,
) -> io::Result<Decision> {
    let tail = |probe: &mut dyn Probe, from: u64| -> io::Result<bool> {
        let bytes = read_bytes(probe, path)?;
        let from = usize::try_from(from).map_err(io::Error::other)?;
        Ok(bytes.as_deref().and_then(|b| b.get(from..)) == Some(data))
    };
    let n = data.len() as u64;
    Ok(match (was, now) {
        (State::Absent, State::Absent) => Decision::Resend,
        (State::Absent, State::Present(entry))
            if entry.kind == EntryKind::File && entry.size == n && tail(probe, 0)? =>
        {
            done(name)
        }
        (State::Present(before), State::Present(after)) if was.same(now) => {
            if after.size == before.size {
                Decision::Resend
            } else if after.size == before.size + n && tail(probe, before.size)? {
                done(name)
            } else {
                changed(name, path)
            }
        }
        _ => changed(name, path),
    })
}

fn read_bytes(probe: &mut dyn Probe, path: &str) -> io::Result<Option<Vec<u8>>> {
    let reply = probe.probe(
        "hd:FsRead",
        "read_bytes",
        encode(&Path(path.to_owned())).done(),
    )?;
    let read = Result::<Vec<u8>, FsError>::dec(&mut Dec::new(&reply)).map_err(io::Error::other)?;
    Ok(read.ok())
}

fn read_link(probe: &mut dyn Probe, path: &str) -> io::Result<Option<String>> {
    let reply = probe.probe(
        "hd:FsRead",
        "read_link",
        encode(&Path(path.to_owned())).done(),
    )?;
    // `read_link` answers `Path?`: `.None` for a path that is not a link.
    let read =
        Result::<Option<Path>, FsError>::dec(&mut Dec::new(&reply)).map_err(io::Error::other)?;
    Ok(read.ok().flatten().map(|Path(p)| p))
}

#[cfg(test)]
#[path = "decide_tests.rs"]
mod tests;
