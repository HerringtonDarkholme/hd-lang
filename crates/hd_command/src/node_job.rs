//! Node's lifetime is owned by the CLI's control connection, including when
//! SIGKILL prevents Rust destructors from running. Like `CPython`'s resource
//! tracker and our process-job helper, a supervisor observes EOF and cleans up.
//! It inherits the program's stdio; the private connection carries only status.
//! One helper per Node process, O(argument bytes) setup, O(1) idle work: no polls.
//!
//! The duplex control link deliberately uses loopback TCP on Unix and Windows.
//! All three standard descriptors belong to guest/session I/O. An inherited
//! Unix pipe would need separate descriptor mapping and close-on-exec handling
//! (stable `Command` exposes no extra-descriptor mapping), alongside a Windows
//! transport. One Tokio stream keeps startup, foreground, errors and EOF cleanup
//! on the same path, preserves inherited stdio, and needs neither a `pre_exec`
//! hook nor another descriptor-mapping dependency. The price is a loopback
//! socket/listener rather than Unix pipes; it carries no program I/O.

use std::io;
use std::ops::{Deref, DerefMut};
use std::process::{Child, Command, ExitStatus};

pub(crate) struct NodeChild {
    child: Child,
    #[cfg(unix)]
    foreground: Option<hd_run::foreground::Foreground>,
    #[cfg(any(unix, windows))]
    control: Option<std::net::TcpStream>,
    status: Option<ExitStatus>,
    cancelled: bool,
}

impl Deref for NodeChild {
    type Target = Child;
    fn deref(&self) -> &Child {
        &self.child
    }
}
impl DerefMut for NodeChild {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.child
    }
}

#[cfg_attr(
    not(unix),
    expect(unused_variables, reason = "terminal foreground belongs to Unix jobs")
)]
pub(crate) fn spawn(mut command: Command, foreground: bool) -> io::Result<NodeChild> {
    #[cfg(any(unix, windows))]
    if command
        .get_args()
        .next()
        .is_some_and(|arg| arg == "--node-job")
    {
        let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
        // The consumed builder keeps this private footer out of the user's
        // argv and environment, including a builder's explicitly set values.
        command.arg(listener.local_addr()?.to_string());
        listener.set_nonblocking(true)?;
        let mut child = command.spawn().map_err(|error| {
            io::Error::other(format!("the Node supervisor cannot start: {error}"))
        })?;
        // Startup is bounded even when the helper fails before connecting.
        // The connection is established before the helper starts any Node.
        let accepted = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .and_then(|runtime| {
                runtime.block_on(async {
                    let listener = tokio::net::TcpListener::from_std(listener)?;
                    let (stream, _) =
                        tokio::time::timeout(std::time::Duration::from_secs(5), listener.accept())
                            .await
                            .map_err(io::Error::other)??;
                    stream.into_std()
                })
            });
        let stream = match accepted {
            Ok(stream) => stream,
            Err(error) => {
                #[cfg(unix)]
                {
                    let pid = rustix::process::Pid::from_child(&child);
                    let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
                }
                #[cfg(windows)]
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
        };
        let mut node = NodeChild {
            child,
            #[cfg(unix)]
            foreground: None,
            control: Some(stream),
            status: None,
            cancelled: false,
        };
        // Preserve spawn errors (notably a missing Node executable) instead
        // of reporting the supervisor's status as the program's status.
        if let Some(control) = &mut node.control {
            use std::io::{Read as _, Write as _};
            control.set_nonblocking(false)?;
            control.set_nodelay(true)?;
            control.set_read_timeout(Some(std::time::Duration::from_secs(5)))?;
            // Node cannot start before its owner holds the lifetime stream.
            control.write_all(&[0])?;
            let mut raw = [0; 4];
            control.read_exact(&mut raw)?;
            let error = i32::from_le_bytes(raw);
            if error == i32::MIN {
                let mut message = String::new();
                control.read_to_string(&mut message)?;
                return Err(io::Error::other(message));
            }
            if error != 0 {
                return Err(io::Error::from_raw_os_error(error));
            }
            control.read_exact(&mut raw)?;
            #[cfg(unix)]
            if foreground {
                node.foreground = hd_run::foreground::Foreground::give_to(u32::from_le_bytes(raw))?;
            }
            control.set_read_timeout(None)?;
            // The helper keeps Node waitable until its group has received
            // the terminal, including a Node that already exited or stopped.
            control.write_all(&[0])?;
        }
        return Ok(node);
    }
    let child = command.spawn()?;
    let node = NodeChild {
        child,
        #[cfg(unix)]
        foreground: None,
        #[cfg(any(unix, windows))]
        control: None,
        status: None,
        cancelled: false,
    };
    #[cfg(unix)]
    let node = {
        let mut node = node;
        if foreground {
            node.foreground = hd_run::foreground::Foreground::give_to(node.child.id())?;
        }
        node
    };
    Ok(node)
}

impl NodeChild {
    pub(crate) fn wait(&mut self) -> io::Result<ExitStatus> {
        if let Some(status) = self.status {
            return Ok(status);
        }
        let mut status = self.child.wait()?;
        #[cfg(any(unix, windows))]
        if let Some(mut control) = self.control.take() {
            use std::io::Read as _;
            let mut raw = [0; 4];
            let read = control.read_exact(&mut raw);
            if read.is_ok() {
                #[cfg(unix)]
                {
                    use std::os::unix::process::ExitStatusExt as _;
                    status = ExitStatus::from_raw(i32::from_le_bytes(raw));
                }
                #[cfg(windows)]
                {
                    use std::os::windows::process::ExitStatusExt as _;
                    status = ExitStatus::from_raw(u32::from_le_bytes(raw));
                }
            } else if status.success() {
                return Err(io::Error::other("Node supervisor returned no exit status"));
            }
        }
        self.status = Some(status);
        Ok(status)
    }

    pub(crate) fn kill(&mut self) -> io::Result<()> {
        if self.cancelled {
            return Ok(());
        }
        #[cfg(any(unix, windows))]
        if let Some(control) = &self.control {
            // Keep the read half open for Node's actual exit status. Keeping
            // the connection also makes repeated cancellation idempotent.
            control.shutdown(std::net::Shutdown::Write)?;
            self.cancelled = true;
            return Ok(());
        }
        self.child.kill()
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

#[cfg(any(unix, windows))]
pub(crate) fn run() -> std::process::ExitCode {
    match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .and_then(|runtime| runtime.block_on(supervise()))
    {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("node supervisor: {error}");
            std::process::ExitCode::from(crate::HD_FAILURE)
        }
    }
}

#[cfg(any(unix, windows))]
async fn supervise() -> io::Result<()> {
    use process_wrap::tokio::CommandWrap;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    #[cfg(unix)]
    let mut wake = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::user_defined2())?;
    // Terminal signals also reach Node, in this helper's process group.
    // Only Node handles them; the helper must remain alive through cleanup.
    let _signals =
        hd_run::signals::forward(&hd_run::signals::Kind::ALL, |_| {}).map_err(io::Error::other)?;
    let mut args = std::env::args_os().skip(2).collect::<Vec<_>>();
    let address = args
        .pop()
        .ok_or_else(|| io::Error::other("missing parent connection"))?;
    let address = address
        .to_str()
        .ok_or_else(|| io::Error::other("invalid parent connection"))?;
    let mut control = tokio::net::TcpStream::connect(address).await?;
    control.set_nodelay(true)?;
    let mut ready = [0];
    if control.read_exact(&mut ready).await.is_err() {
        return Ok(());
    }
    let mut args = args.into_iter();
    let program = args
        .next()
        .ok_or_else(|| io::Error::other("missing Node executable"))?;
    let mut command = tokio::process::Command::new(program);
    command
        .args(args)
        .stdin(std::process::Stdio::inherit())
        .stdout(std::process::Stdio::inherit())
        .stderr(std::process::Stdio::inherit())
        .kill_on_drop(true);
    let mut wrapped = CommandWrap::from(command);
    #[cfg(windows)]
    wrapped.wrap(process_wrap::tokio::JobObject);
    #[cfg(unix)]
    wrapped.wrap(process_wrap::tokio::ProcessGroup::leader());
    // Node owns its group; the supervisor survives that group's SIGTTIN or
    // SIGSTOP, so control EOF can still end and reap a stopped program.
    let mut child = match wrapped.spawn() {
        Ok(child) => child,
        Err(error) => {
            // The parent shares this OS's error codes and restores io::Error.
            control
                .write_all(&error.raw_os_error().unwrap_or(i32::MIN).to_le_bytes())
                .await?;
            if error.raw_os_error().is_none() {
                control.write_all(error.to_string().as_bytes()).await?;
            }
            // The caller reports this spawn error with its existing engine
            // diagnostic. Do not print a second supervisor diagnostic.
            return Ok(());
        }
    };
    drop(wrapped);
    let pid = child
        .id()
        .expect("ruled out: the spawned OS child has not been waited");
    let announced = async {
        control.write_all(&0i32.to_le_bytes()).await?;
        control.write_all(&pid.to_le_bytes()).await
    }
    .await;
    if announced.is_err() {
        child.start_kill()?;
        child.inner_mut().wait().await?;
        return Ok(());
    }
    // Do not reap a fast exit before the parent hands off the foreground:
    // the group id must not disappear or be reused during that handoff.
    let _ = control.read_exact(&mut ready).await;
    let mut byte = [0];
    let status = loop {
        #[cfg(unix)]
        let notified = wake.recv();
        #[cfg(windows)]
        let notified = std::future::pending::<Option<()>>();
        tokio::select! {
            biased;
            _ = control.read(&mut byte) => {
                child.start_kill()?;
                break child.inner_mut().wait().await?;
            }
            status = child.inner_mut().wait() => break status?,
            _ = notified => {
                #[cfg(unix)]
                if let Some(pid) = child.id().and_then(|pid| i32::try_from(pid).ok()) {
                    let _ = nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), super::node::FORWARD);
                }
            }
        }
    };
    #[cfg(unix)]
    let raw = {
        use std::os::unix::process::ExitStatusExt as _;
        status.into_raw().to_le_bytes()
    };
    #[cfg(windows)]
    let raw = {
        use std::os::windows::process::ExitStatusExt as _;
        status.into_raw().to_le_bytes()
    };
    // A cancelled parent has closed the connection; its result is immaterial.
    let _ = control.write_all(&raw).await;
    Ok(())
}
