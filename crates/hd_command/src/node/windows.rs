//! Node on Windows, which a Job ends with this process: the program `hd` cannot own one. It
//! says what Node runs (`selfhost/src/unified/node.hd`), and here it starts and is waited for.
#![allow(unsafe_code)]

use std::io::{self, BufRead as _, BufReader};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::process::{Child, Command, ExitStatus, Stdio};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};

use hd_base::wire::Reader;

use crate::asked::{strings, text, whole};

/// A Node process. Dropping it kills it, and what it started.
struct Node {
    child: Box<dyn process_wrap::std::ChildWrapper>,
    _job: OwnerJob,
}

impl Node {
    /// Starts `node` with the words that a job has.
    fn command(r: &mut Reader<'_>) -> Command {
        let mut command = Command::new("node");
        command.args(strings(r));
        command
    }

    fn start(command: Command) -> io::Result<Self> {
        // cost: one Node process; the existing Windows resume scan is O(system threads).
        let (child, job) = start(command)?;
        Ok(Self { child, _job: job })
    }

    fn child(&mut self) -> &mut Child {
        // SAFETY: our only wrapper is JobObject. We use the native child for stdio and the
        // parent's status; the wrapper's cached wait result is never used.
        unsafe { self.child.try_inner_child_mut() }.expect("ruled out: Job wraps the native child")
    }

    fn wait(&mut self) -> io::Result<ExitStatus> {
        self.child().wait()
    }
}

/// `node run`: runs a program with this process's streams, and gives 0 and its status, or 1 if
/// there is no Node.
pub(crate) fn run(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let command = Node::command(r);
    let here = text(r);
    whole(r)?;
    // The program `hd` has nothing left to do in its own directory.
    if let Some(here) = here {
        std::env::set_current_dir(here).map_err(|e| format!("{here}: {e}"))?;
    }
    match Node::start(command).and_then(|mut node| node.wait()) {
        // `STATUS_CONTROL_C_EXIT`.
        Ok(s) if s.code() == Some(0xC000_013A_u32.cast_signed()) => Ok(vec![0, 130]),
        Ok(s) if s.success() => Ok(vec![0, 0]),
        Ok(s) => Ok(vec![
            0,
            u8::try_from(s.code().unwrap_or(1).clamp(1, 255)).unwrap_or(1),
        ]),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(vec![1]),
        Err(e) => Err(e.to_string()),
    }
}

/// What a host that ran test cases did, once it has ended.
pub(crate) struct Closed {
    pub(crate) code: Option<i32>,
    /// The same in words.
    pub(crate) status: String,
    pub(crate) stderr: String,
}

/// The command of a job `node test`.
pub(crate) fn batch(r: &mut Reader<'_>) -> Result<Command, String> {
    let mut command = Node::command(r);
    command
        .current_dir(r.str())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    whole(r).map(|()| command)
}

/// Runs the cases of a package's test programs, and hands each line that the host writes to
/// `heard`.
///
/// cost: one Node process, a thread for its errors, and one step for each line.
pub(crate) fn run_batch(command: Command, heard: &mut dyn FnMut(&str)) -> Result<Closed, String> {
    let why = |e: io::Error| format!("node: {e}");
    let mut node = Node::start(command).map_err(why)?;
    let stdout = node
        .child()
        .stdout
        .take()
        .ok_or("node: no standard output")?;
    let stderr = node
        .child()
        .stderr
        .take()
        .ok_or("node: no standard error")?;
    // cost: one thread per Node process, or a full pipe of errors would hold it up.
    let errors = std::thread::spawn(move || io::read_to_string(stderr));
    for line in BufReader::new(stdout).lines() {
        heard(&line.map_err(why)?);
    }
    let status = node.wait().map_err(why)?;
    let stderr = errors
        .join()
        .map_err(|_| "node: diagnostic reader failed".to_owned())?
        .map_err(why)?;
    Ok(Closed {
        code: status.code(),
        status: status.to_string(),
        stderr,
    })
}

struct OwnerJob(OwnedHandle);
impl OwnerJob {
    fn new() -> io::Result<Self> {
        // SAFETY: unnamed non-inheritable Job; ownership transfers to RAII.
        let raw = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = Self(unsafe { OwnedHandle::from_raw_handle(raw) });
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: info is the matching fixed-size Win32 structure; the Job
        // remains owned and its only handle is never inherited by Node.
        if unsafe {
            SetInformationJobObject(
                raw,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&info).cast(),
                u32::try_from(std::mem::size_of_val(&info))
                    .expect("ruled out: fixed Win32 Job structure is smaller than a DWORD"),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }
    fn assign(&self, child: &Child) -> io::Result<()> {
        // SAFETY: both handles are borrowed live owned objects.
        if unsafe { AssignProcessToJobObject(self.0.as_raw_handle(), child.as_raw_handle()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

// cost: fixed owner Job plus existing O(system threads) resume scan.
fn start(command: Command) -> io::Result<(Box<dyn process_wrap::std::ChildWrapper>, OwnerJob)> {
    // process-wrap's std JobObject assigns/resumes suspended children, but
    // unlike its Tokio wrapper hardcodes kill_on_drop=false. Keep a small
    // owning Job as well, assigned before that wrapper can resume Node.
    // This preserves synchronous stdio and Rust 1.97 compatibility.
    let job = OwnerJob::new()?;
    let mut wrapped = process_wrap::std::CommandWrap::from(command);
    wrapped.wrap(process_wrap::std::JobObject);
    let child = wrapped.spawn_with(|command| {
        // cost: exactly one suspended Node process, with its argv/environment.
        let mut child = hd_base::process::synchronized(|| command.spawn())?;
        if let Err(error) = job.assign(&child) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        Ok(child)
    })?;
    Ok((child, job))
}
