//! One ordered writer owns both output streams. A console write blocks
//! until its stream has taken every byte. Barriers at run boundaries drain
//! accepted bytes, including output preceding a panic.
//!
//! While the writer thread has nothing queued, a write goes straight to
//! its stream on the program thread, which is nonblocking. What a short
//! write or `WouldBlock` leaves goes to the thread, and so does every
//! write while the thread has chunks queued, which keeps both streams in
//! order. Windows, where a process stream blocks, always uses the thread. A
//! runtime that is not [`crate::WHOLE`] has no thread: nothing there ends a
//! wait for a stream's reader.
use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};

use crate::runtime::reactor::Stream;

type Streams = (Box<dyn Write + Send>, Box<dyn Write + Send>);
enum Message {
    Write(Stream, Vec<u8>, Option<Sender<Result<(), OutputError>>>),
    Drain(Sender<()>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputError {
    Closed,
    Other(i32),
}

impl OutputError {
    fn from(error: &std::io::Error) -> Self {
        match error.kind() {
            std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::NotConnected => Self::Closed,
            _ => Self::Other(error.raw_os_error().unwrap_or(0)),
        }
    }
}

/// The largest slice passed to one stream write.
const CHUNK: usize = 65536;

pub struct Output {
    streams: Arc<Mutex<Streams>>,
    /// Chunks sent to the writer thread that it has not finished.
    queued: Arc<AtomicUsize>,
    sender: Option<crate::Only<Sender<Message>>>,
    thread: Option<crate::Only<std::thread::JoinHandle<()>>>,
}

impl Output {
    #[must_use]
    pub fn new(out: Box<dyn Write + Send>, err: Box<dyn Write + Send>) -> Self {
        Self {
            streams: Arc::new(Mutex::new((out, err))),
            queued: Arc::new(AtomicUsize::new(0)),
            sender: None,
            thread: None,
        }
    }

    /// Writes `bytes` to `to` on the program thread when the writer thread
    /// has nothing queued: `Ok(None)` once every byte is written, an error
    /// when the stream fails, or `Ok(Some(rest))` for bytes the caller hands
    /// to [`Output::write`].
    pub(super) fn write_now(
        &mut self,
        to: Stream,
        bytes: Vec<u8>,
    ) -> Result<Option<Vec<u8>>, OutputError> {
        if !cfg!(unix) || self.queued.load(Ordering::SeqCst) != 0 {
            return Ok(Some(bytes));
        }
        let mut streams = self.streams.lock().unwrap_or_else(PoisonError::into_inner);
        let stream = match to {
            Stream::Out => &mut streams.0,
            Stream::Err => &mut streams.1,
        };
        let mut at = 0;
        while at < bytes.len() {
            match stream.write(&bytes[at..bytes.len().min(at + CHUNK)]) {
                Ok(0) => return Err(OutputError::Other(0)),
                Ok(n) => at += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(error) => return Err(OutputError::from(&error)),
            }
        }
        stream.flush().map_err(|error| OutputError::from(&error))?;
        if at == bytes.len() {
            return Ok(None);
        }
        Ok(Some(if at == 0 { bytes } else { bytes[at..].to_vec() }))
    }

    /// Writes `bytes` to `to` and waits for its reader where it must: an executable has
    /// no time limit that ends such a wait.
    fn write_all(&self, to: Stream, bytes: &[u8]) -> Result<(), OutputError> {
        let mut streams = self.streams.lock().unwrap_or_else(PoisonError::into_inner);
        write_to(&mut streams, to, bytes)
    }

    /// Another writer on the same streams, which a step instance's host
    /// writes through. It shares the count of queued chunks, so a direct
    /// write never passes one this writer's thread or the other's holds.
    pub(super) fn beside(&self) -> Self {
        Self {
            streams: Arc::clone(&self.streams),
            queued: Arc::clone(&self.queued),
            sender: None,
            thread: None,
        }
    }

    fn ensure_thread(&mut self) {
        if self.sender.is_none() {
            let streams = Arc::clone(&self.streams);
            let queued = Arc::clone(&self.queued);
            let (send, recv) = channel();
            // cost: one thread for the process, at the first write that waits.
            self.thread = crate::only(std::thread::spawn(move || {
                while let Ok(message) = recv.recv() {
                    match message {
                        Message::Write(to, bytes, done) => {
                            let mut streams =
                                streams.lock().unwrap_or_else(PoisonError::into_inner);
                            let result = write_to(&mut streams, to, &bytes);
                            drop(streams);
                            queued.fetch_sub(1, Ordering::SeqCst);
                            if let Some(done) = done {
                                let _ = done.send(result);
                            }
                        }
                        Message::Drain(done) => {
                            let _ = done.send(());
                        }
                    }
                }
            }));
            self.sender = crate::only(send);
        }
    }

    fn queue(&mut self, to: Stream, bytes: Vec<u8>, done: Option<Sender<Result<(), OutputError>>>) {
        self.ensure_thread();
        self.queued.fetch_add(1, Ordering::SeqCst);
        if self
            .sender
            .as_ref()
            .unwrap()
            .send(Message::Write(to, bytes, done))
            .is_err()
        {
            self.queued.fetch_sub(1, Ordering::SeqCst);
        }
    }

    /// Queues `bytes` for `to` after everything already accepted. It goes
    /// straight to the stream when it can ([`Output::write_now`]). A host
    /// diagnostic write keeps the prior policy of dropping a failed stream.
    pub(super) fn write(&mut self, to: Stream, bytes: Vec<u8>) {
        let Ok(Some(bytes)) = self.write_now(to, bytes) else {
            return;
        };
        if crate::WHOLE {
            self.queue(to, bytes, None);
        } else {
            let _ = self.write_all(to, &bytes);
        }
    }

    /// Writes `bytes` to `to` after everything already accepted, and returns
    /// once the stream has taken every byte: the caller's thread may block.
    pub fn write_blocking(&mut self, to: Stream, bytes: Vec<u8>) -> Result<(), OutputError> {
        let Some(bytes) = self.write_now(to, bytes)? else {
            return Ok(());
        };
        if !crate::WHOLE {
            return self.write_all(to, &bytes);
        }
        let (done, result) = channel();
        self.queue(to, bytes, Some(done));
        result.recv().unwrap_or(Err(OutputError::Closed))
    }

    pub(super) fn drain(&self) {
        if let Some(sender) = &self.sender {
            let (done, drained) = channel();
            if sender.send(Message::Drain(done)).is_ok() {
                let _ = drained.recv();
            }
        }
    }
}

/// Writes all of `bytes` to the stream `to`, which may wait for its reader.
fn write_to(streams: &mut Streams, to: Stream, bytes: &[u8]) -> Result<(), OutputError> {
    let stream = match to {
        Stream::Out => &mut streams.0,
        Stream::Err => &mut streams.1,
    };
    let written = (bytes.chunks(CHUNK)).try_for_each(|chunk| stream.write_all(chunk));
    (written.and_then(|()| stream.flush())).map_err(|error| OutputError::from(&error))
}

impl Drop for Output {
    fn drop(&mut self) {
        // Closing the queue drains accepted writes before joining.
        self.sender.take();
        if let Some(thread) = self.thread.take() {
            let _ = crate::taken(thread).join();
        }
    }
}

// A process pipe must not hold a blocking syscall after cancellation. Use
// nonblocking writes even when stdout was inherited in blocking mode. Restore
// its flags before returning, so the embedding keeps its descriptor settings.
/// A process descriptor with a nonblocking probe and readiness-based completion.
#[cfg(unix)]
pub struct ProcessStream<T>(pub T);

#[cfg(unix)]
impl<T: std::os::fd::AsFd + Send> Write for ProcessStream<T> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        write_nonblocking(&self.0, bytes)
    }

    fn write_all(&mut self, mut bytes: &[u8]) -> std::io::Result<()> {
        use std::io::ErrorKind;
        while !bytes.is_empty() {
            match write_nonblocking(&self.0, bytes) {
                Ok(0) => return Err(ErrorKind::WriteZero.into()),
                Ok(n) => bytes = &bytes[n..],
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) if error.kind() == ErrorKind::WouldBlock => writable(&self.0)?,
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(()) // Writes go directly to the descriptor, without a stdio buffer.
    }
}

/// Waits until `fd` takes a write, or its reader is gone.
#[cfg(unix)]
fn writable(fd: &impl std::os::fd::AsFd) -> std::io::Result<()> {
    use rustix::event::{PollFd, PollFlags, poll};
    let mut fds = [PollFd::new(fd, PollFlags::OUT)];
    match poll(&mut fds, None) {
        // macOS cannot poll every device: try again soon.
        Ok(_) if fds[0].revents().contains(PollFlags::NVAL) => {
            std::thread::sleep(std::time::Duration::from_millis(1));
            Ok(())
        }
        Ok(_) | Err(rustix::io::Errno::INTR) => Ok(()),
        Err(error) => Err(error.into()),
    }
}

#[cfg(unix)]
fn write_nonblocking(fd: &impl std::os::fd::AsFd, bytes: &[u8]) -> std::io::Result<usize> {
    use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
    use std::sync::{Mutex, PoisonError};
    static FLAGS: Mutex<()> = Mutex::new(());
    let _guard = FLAGS.lock().unwrap_or_else(PoisonError::into_inner);
    let flags = fcntl_getfl(fd)?;
    let changed = !flags.contains(OFlags::NONBLOCK);
    if changed {
        fcntl_setfl(fd, flags | OFlags::NONBLOCK)?;
    }
    let result = rustix::io::write(fd, bytes).map_err(Into::into);
    if changed {
        // Do not replace a successful short write with an error: retrying
        // its bytes would duplicate them. The original descriptor is live.
        let _ = fcntl_setfl(fd, flags);
    }
    result
}

pub(super) fn process_stdout() -> Box<dyn Write + Send> {
    #[cfg(unix)]
    return Box::new(ProcessStream(std::io::stdout()));
    #[cfg(not(unix))]
    Box::new(std::io::stdout())
}

pub(super) fn process_stderr() -> Box<dyn Write + Send> {
    #[cfg(unix)]
    return Box::new(ProcessStream(std::io::stderr()));
    #[cfg(not(unix))]
    Box::new(std::io::stderr())
}
