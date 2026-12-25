//! Node lifetime follows its CLI owner without an extra process or socket.
//! Linux uses PDEATHSIG; Windows owns a kill-on-close Job; macOS
//! holds the sole writer of an inherited pipe watched by a Node worker.
//! The worker observes EOF even during busy guest code. A stopped group is
//! resumed by POSIX orphan-group SIGHUP/SIGCONT when its owner dies.
//! O(1) kernel resources per invocation and no polling or accumulated state.

use std::io;
use std::ops::{Deref, DerefMut};
use std::process::{Child, Command, ExitStatus};

/// A Node process. Dropping it kills it, and its group.
pub struct NodeChild {
    #[cfg(not(windows))]
    child: Child,
    #[cfg(windows)]
    child: Box<dyn process_wrap::std::ChildWrapper>,
    #[cfg(windows)]
    _job: windows::OwnerJob,
    #[cfg(target_os = "macos")]
    _owner: std::io::PipeWriter,
    #[cfg(unix)]
    foreground: Option<hd_run::foreground::Foreground>,
    status: Option<ExitStatus>,
    cancelled: bool,
}

impl Deref for NodeChild {
    type Target = Child;
    fn deref(&self) -> &Child {
        #[cfg(not(windows))]
        {
            &self.child
        }
        #[cfg(windows)]
        {
            self.child
                .try_inner_child()
                .expect("ruled out: Job wraps the native child")
        }
    }
}
#[allow(unsafe_code)]
impl DerefMut for NodeChild {
    fn deref_mut(&mut self) -> &mut Child {
        #[cfg(not(windows))]
        {
            &mut self.child
        }
        #[cfg(windows)]
        {
            // SAFETY: our only wrapper is JobObject. We use the native
            // child for stdio and parent status; job cancellation remains on
            // the wrapper, whose cached wait result is never used.
            unsafe { self.child.try_inner_child_mut() }
                .expect("ruled out: Job wraps the native child")
        }
    }
}

/// Starts `command`, whose process ends with this one. With `foreground` it
/// takes the terminal.
///
/// # Errors
/// The process does not start.
// cost: one Node process; O(argument bytes) setup and fixed owner resources.
pub fn spawn(command: Command, foreground: bool) -> io::Result<NodeChild> {
    #[cfg(not(windows))]
    let mut command = command;
    #[cfg(target_os = "linux")]
    die_with_linux_parent(&mut command);
    #[cfg(target_os = "macos")]
    let owner = inherit_owner(&mut command)?;
    #[cfg(not(windows))]
    // cost: one native Node process with O(argv/environment bytes) spawn setup.
    let child = hd_base::process::synchronized(|| command.spawn())?;
    #[cfg(windows)]
    // cost: one spawn; the existing Windows resume scan is O(system threads).
    let (child, job) = windows::spawn(command)?;
    #[cfg(not(windows))]
    drop(command); // closes the parent's read end, leaving only Node's reader
    let node = NodeChild {
        child,
        #[cfg(windows)]
        _job: job,
        #[cfg(target_os = "macos")]
        _owner: owner,
        #[cfg(unix)]
        foreground: None,
        status: None,
        cancelled: false,
    };
    #[cfg(unix)]
    let node = {
        let mut node = node;
        if foreground {
            node.foreground = hd_run::foreground::Foreground::give_to(node.id())?;
        }
        node
    };
    #[cfg(not(unix))]
    let _ = foreground;
    Ok(node)
}

/// Linux owns this lifetime in the kernel, without another process or thread.
/// Like systemd's `PR_SET_PDEATHSIG` setup, install the signal before checking
/// the captured parent: death before installation must refuse exec as well.
/// The child hook performs only async-signal-safe syscalls; no heap or locks.
#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
fn die_with_linux_parent(command: &mut Command) {
    use std::os::unix::process::CommandExt as _;
    let parent = nix::unistd::getpid();
    // SAFETY: between fork and exec, prctl/getppid are direct syscalls and
    // errno conversion allocates nothing. All captured data is a numeric PID.
    unsafe {
        command.pre_exec(move || {
            nix::sys::prctl::set_pdeathsig(nix::sys::signal::Signal::SIGKILL)?;
            if nix::unistd::getppid() != parent {
                return Err(std::io::Error::from_raw_os_error(libc::ESRCH));
            }
            Ok(())
        });
    }
}

/// Only the child clears CLOEXEC on its read end. The parent's write end
/// remains CLOEXEC and is never inherited by Node or another executed child.
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
fn inherit_owner(command: &mut Command) -> io::Result<std::io::PipeWriter> {
    use std::os::fd::{AsFd, AsRawFd};
    use std::os::unix::process::CommandExt as _;
    let (reader, writer) = hd_base::process::pipe()?;
    // Closed standard descriptors stay closed: keep this private pipe above
    // 0/1/2 even when pipe() initially reused one of those vacant numbers.
    let reader = if reader.as_raw_fd() < 3 {
        std::io::PipeReader::from(rustix::io::fcntl_dupfd_cloexec(&reader, 3)?)
    } else {
        reader
    };
    let writer = if writer.as_raw_fd() < 3 {
        std::io::PipeWriter::from(rustix::io::fcntl_dupfd_cloexec(&writer, 3)?)
    } else {
        writer
    };
    command.arg(format!("--hd-node-owner-fd={}", reader.as_raw_fd()));
    // SAFETY: fcntl is async-signal-safe. The closure owns the read end and
    // only clears its descriptor flag: no allocation, locks, or Rust I/O.
    unsafe {
        command.pre_exec(move || {
            nix::fcntl::fcntl(
                reader.as_fd(),
                nix::fcntl::FcntlArg::F_SETFD(nix::fcntl::FdFlag::empty()),
            )?;
            Ok(())
        });
    }
    Ok(writer)
}

impl NodeChild {
    /// # Errors
    /// The operating system refuses.
    pub fn wait(&mut self) -> io::Result<ExitStatus> {
        if let Some(status) = self.status {
            return Ok(status);
        }
        let status = self.deref_mut().wait()?;
        self.status = Some(status);
        Ok(status)
    }

    /// # Errors
    /// The operating system refuses.
    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        if self.status.is_none() {
            self.status = self.deref_mut().try_wait()?;
        }
        Ok(self.status)
    }

    /// # Errors
    /// The operating system refuses.
    pub fn kill(&mut self) -> io::Result<()> {
        if self.cancelled || self.status.is_some() {
            return Ok(());
        }
        #[cfg(unix)]
        {
            let pid = rustix::process::Pid::from_child(self);
            match rustix::process::kill_process_group(pid, rustix::process::Signal::KILL) {
                Ok(()) => {}
                // A test/embedder may supply an ordinary child with no own group.
                Err(rustix::io::Errno::SRCH) => self.deref_mut().kill()?,
                Err(error) => return Err(error.into()),
            }
        }
        #[cfg(windows)]
        self.child.start_kill()?;
        #[cfg(not(any(unix, windows)))]
        self.deref_mut().kill()?;
        self.cancelled = true;
        Ok(())
    }
}

impl Drop for NodeChild {
    fn drop(&mut self) {
        if self.status.is_none() {
            let _ = self.kill();
            let _ = self.wait();
        }
        #[cfg(unix)]
        drop(self.foreground.take());
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows {
    use super::{Child, Command, io};
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };

    pub(super) struct OwnerJob(OwnedHandle);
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
            if unsafe { AssignProcessToJobObject(self.0.as_raw_handle(), child.as_raw_handle()) }
                == 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }
    }

    // cost: fixed owner Job plus existing O(system threads) resume scan.
    pub(super) fn spawn(
        command: Command,
    ) -> io::Result<(Box<dyn process_wrap::std::ChildWrapper>, OwnerJob)> {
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
}
