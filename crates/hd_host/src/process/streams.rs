//! The pipes of a child on Windows. Tokio's pipe there owns blocking IO state, which has
//! to outlive a cancelled read or write so that no pending bytes are lost. So one that
//! another child is given keeps it, and a task copies, as Go's os/exec does for non-file
//! IO.

use std::fs::File;
use std::io;
use tokio::io::{AsyncRead, AsyncWrite};

pub(crate) type Reader = Box<dyn AsyncRead + Unpin + Send>;
pub(crate) type Writer = Box<dyn AsyncWrite + Unpin + Send>;

/// A bounded streaming adaptation owns one OS endpoint in the child and one
/// copy task. No task or buffer survives cancellation of its owning request.
#[derive(Default)]
pub(crate) struct Relays(Vec<(bool, tokio::task::JoinHandle<io::Result<u64>>)>);

impl Relays {
    pub(crate) fn reader(&mut self, mut source: Reader) -> io::Result<File> {
        let (read, write) = pipe()?;
        let mut write = tokio::fs::File::from_std(write);
        self.0.push((
            true,
            // cost: one relay task per routed stream; it copies each byte once.
            tokio::spawn(async move { tokio::io::copy(&mut source, &mut write).await }),
        ));
        Ok(read)
    }

    pub(crate) fn writer(&mut self, mut destination: Writer) -> io::Result<File> {
        let (read, write) = pipe()?;
        let mut read = tokio::fs::File::from_std(read);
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
    use std::os::windows::io::OwnedHandle;
    let (read, write) = hd_base::process::pipe()?;
    Ok((
        File::from(OwnedHandle::from(read)),
        File::from(OwnedHandle::from(write)),
    ))
}
