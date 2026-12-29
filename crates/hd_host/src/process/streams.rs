//! Preserve native pipe ownership until routing, following Tokio's consuming
//! conversion: it deregisters the pipe and restores blocking mode before the
//! descriptor is inherited. In-memory named-child streams retain their bounded
//! transport and use the streaming adapter, as Go os/exec does for non-file IO.

use std::fs::File;
use std::io;
use tokio::io::{AsyncRead, AsyncWrite, DuplexStream};

pub(crate) type Reader = Box<dyn ReadPipe>;
pub(crate) type Writer = Box<dyn WritePipe>;

pub(crate) enum Source<T> {
    #[cfg(unix)]
    File(File),
    Stream(T),
}

pub(crate) trait ReadPipe: AsyncRead + Unpin + Send {
    fn into_source(self: Box<Self>) -> io::Result<Source<Reader>>;
}

pub(crate) trait WritePipe: AsyncWrite + Unpin + Send {
    fn into_source(self: Box<Self>) -> io::Result<Source<Writer>>;
}

macro_rules! native_pipe {
    ($trait:ident, $type:ty, $alias:ident) => {
        impl $trait for $type {
            fn into_source(self: Box<Self>) -> io::Result<Source<$alias>> {
                #[cfg(unix)]
                {
                    let owned = (*self).into_owned_fd()?;
                    Ok(Source::File(File::from(owned)))
                }
                #[cfg(windows)]
                {
                    // Tokio's Windows pipe owns blocking IO state. Retain it
                    // across a cancelled read/write so no pending bytes are
                    // lost by converting only its underlying OS handle.
                    Ok(Source::Stream(self))
                }
            }
        }
    };
}

native_pipe!(ReadPipe, tokio::process::ChildStdout, Reader);
native_pipe!(ReadPipe, tokio::process::ChildStderr, Reader);
native_pipe!(WritePipe, tokio::process::ChildStdin, Writer);

impl ReadPipe for DuplexStream {
    fn into_source(self: Box<Self>) -> io::Result<Source<Reader>> {
        Ok(Source::Stream(self))
    }
}

impl WritePipe for DuplexStream {
    fn into_source(self: Box<Self>) -> io::Result<Source<Writer>> {
        Ok(Source::Stream(self))
    }
}

// Windows merged capture uses a synchronous pipe with Tokio's file adapter.
// Retaining that adapter preserves any bytes it has already buffered.
#[cfg(windows)]
impl ReadPipe for tokio::fs::File {
    fn into_source(self: Box<Self>) -> io::Result<Source<Reader>> {
        Ok(Source::Stream(self))
    }
}

/// A bounded streaming adaptation owns one OS endpoint in the child and one
/// copy task. No task or buffer survives cancellation of its owning request.
#[derive(Default)]
pub(crate) struct Relays(Vec<(bool, tokio::task::JoinHandle<io::Result<u64>>)>);

impl Relays {
    pub(crate) fn reader(&mut self, mut source: Reader) -> io::Result<File> {
        let (read, write) = pipe()?;
        let mut write = async_writer(write)?;
        self.0.push((
            true,
            // cost: one relay task per routed stream; it copies each byte once.
            tokio::spawn(async move { tokio::io::copy(&mut source, &mut write).await }),
        ));
        Ok(read)
    }

    pub(crate) fn writer(&mut self, mut destination: Writer) -> io::Result<File> {
        let (read, write) = pipe()?;
        let mut read = async_reader(read)?;
        self.0.push((
            false,
            // cost: one relay task per routed stream; it copies each byte once.
            tokio::spawn(async move {
                use tokio::io::AsyncWriteExt;
                let copied = tokio::io::copy(&mut read, &mut destination).await?;
                destination.shutdown().await?;
                Ok(copied)
            }),
        ));
        Ok(write)
    }

    pub(crate) async fn finish(&mut self) -> io::Result<()> {
        // At most three tasks, one per configured slot; each copies bounded
        // chunks with backpressure, independent of the total stream length.
        for (input, task) in &mut self.0 {
            if *input {
                task.abort();
            } else {
                task.await.map_err(io::Error::other)??;
            }
        }
        self.0.clear();
        Ok(())
    }
}

impl Drop for Relays {
    fn drop(&mut self) {
        for (_, task) in &self.0 {
            task.abort();
        }
    }
}

fn pipe() -> io::Result<(File, File)> {
    let (read, write) = hd_base::process::pipe()?;
    #[cfg(unix)]
    let (read, write) = (
        std::os::fd::OwnedFd::from(read),
        std::os::fd::OwnedFd::from(write),
    );
    #[cfg(windows)]
    let (read, write) = (
        std::os::windows::io::OwnedHandle::from(read),
        std::os::windows::io::OwnedHandle::from(write),
    );
    Ok((File::from(read), File::from(write)))
}

#[cfg_attr(
    windows,
    expect(
        clippy::unnecessary_wraps,
        reason = "the Unix branch can fail; the Windows branch cannot"
    )
)]
pub(crate) fn async_reader(file: File) -> io::Result<Reader> {
    #[cfg(windows)]
    {
        Ok(Box::new(tokio::fs::File::from_std(file)))
    }
    #[cfg(unix)]
    {
        let stdout = std::process::ChildStdout::from(std::os::fd::OwnedFd::from(file));
        Ok(Box::new(tokio::process::ChildStdout::from_std(stdout)?))
    }
}

#[cfg_attr(
    windows,
    expect(
        clippy::unnecessary_wraps,
        reason = "the Unix branch can fail; the Windows branch cannot"
    )
)]
pub(crate) fn async_writer(file: File) -> io::Result<Writer> {
    #[cfg(windows)]
    {
        Ok(Box::new(tokio::fs::File::from_std(file)))
    }
    #[cfg(unix)]
    {
        let stdin = std::process::ChildStdin::from(std::os::fd::OwnedFd::from(file));
        Ok(Box::new(tokio::process::ChildStdin::from_std(stdin)?))
    }
}

#[cfg(windows)]
impl WritePipe for tokio::fs::File {
    fn into_source(self: Box<Self>) -> io::Result<Source<Writer>> {
        Ok(Source::Stream(self))
    }
}
