mod tests {
    use hd_run_wasmtime::internals::host::output::*;
    use std::io::Write;
    use std::sync::{Arc, Mutex};

    /// A nonblocking probe with a separate completion operation.
    struct Writer {
        bytes: Arc<Mutex<Vec<u8>>>,
        full: usize,
        calls: Arc<Mutex<(usize, usize)>>,
    }

    struct Failing(std::io::ErrorKind, i32);
    impl Write for Failing {
        fn write(&mut self, _bytes: &[u8]) -> std::io::Result<usize> {
            if self.1 == 0 {
                Err(self.0.into())
            } else {
                Err(std::io::Error::from_raw_os_error(self.1))
            }
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl Write for Writer {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.calls.lock().unwrap().0 += 1;
            if self.full > 0 {
                self.full -= 1;
                return Err(std::io::ErrorKind::WouldBlock.into());
            }
            self.bytes.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn write_all(&mut self, bytes: &[u8]) -> std::io::Result<()> {
            self.calls.lock().unwrap().1 += 1;
            self.bytes.lock().unwrap().extend_from_slice(bytes);
            Ok(())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_blocking_write_to_a_full_stream_returns_once_every_byte_is_written() {
        let bytes = Arc::new(Mutex::new(Vec::new()));
        let calls = Arc::new(Mutex::new((0, 0)));
        let writer = |full| {
            Box::new(Writer {
                bytes: bytes.clone(),
                full,
                calls: calls.clone(),
            })
        };
        let mut output = Output::new(writer(3), writer(0));
        output
            .write_blocking(Stream::Out, b"first ".to_vec())
            .expect("writes");
        assert_eq!(*bytes.lock().unwrap(), b"first ");
        assert_eq!(*calls.lock().unwrap(), (usize::from(cfg!(unix)), 1));
        output
            .write_blocking(Stream::Err, b"second".to_vec())
            .expect("writes");
        assert_eq!(*bytes.lock().unwrap(), b"first second");
    }

    #[test]
    fn a_blocking_write_returns_heap_free_stream_errors() {
        let good = || Box::new(std::io::sink()) as Box<dyn Write + Send>;
        let mut closed = Output::new(Box::new(Failing(std::io::ErrorKind::BrokenPipe, 0)), good());
        assert_eq!(
            closed.write_blocking(Stream::Out, b"x".to_vec()),
            Err(OutputError::Closed)
        );
        let mut other = Output::new(Box::new(Failing(std::io::ErrorKind::Other, 5)), good());
        assert_eq!(
            other.write_blocking(Stream::Out, b"x".to_vec()),
            Err(OutputError::Other(5))
        );
    }
    #[cfg(unix)]
    #[test]
    fn process_pipe_preserves_large_output_and_descriptor_flags() {
        use rustix::fs::{OFlags, fcntl_getfl};
        use std::io::Read;
        for size in [1024 * 1024, 4 * 1024 * 1024] {
            let (mut reader, writer) = hd_base::process::pipe().unwrap();
            let check = writer.try_clone().unwrap();
            let flags = fcntl_getfl(&writer).unwrap();
            let expected: Vec<u8> = (0..=250u8).cycle().take(size).collect();
            let drain = std::thread::spawn(move || {
                let mut bytes = Vec::new();
                reader.read_to_end(&mut bytes).unwrap();
                bytes
            });
            let mut output =
                Output::new(Box::new(ProcessStream(writer)), Box::new(std::io::sink()));
            output
                .write_blocking(Stream::Out, expected.clone())
                .unwrap();
            // macOS may set kernel-private pipe flags after backpressure.
            // Compare mutable output flags, including NONBLOCK.
            assert_eq!(
                fcntl_getfl(&check).unwrap() & (OFlags::NONBLOCK | OFlags::APPEND | OFlags::ASYNC),
                flags & (OFlags::NONBLOCK | OFlags::APPEND | OFlags::ASYNC)
            );
            drop(output);
            drop(check);
            assert_eq!(drain.join().unwrap(), expected);
        }
    }

    #[cfg(unix)]
    #[test]
    fn process_pipe_reports_a_closed_reader() {
        let (reader, writer) = hd_base::process::pipe().unwrap();
        drop(reader);
        let mut output = Output::new(Box::new(ProcessStream(writer)), Box::new(std::io::sink()));
        assert_eq!(
            output.write_blocking(Stream::Out, vec![1; 1024 * 1024]),
            Err(OutputError::Closed)
        );
    }
    #[test]
    fn queued_completion_retries_interrupted_and_short_writes() {
        struct Short {
            bytes: Arc<Mutex<Vec<u8>>>,
            calls: usize,
        }
        impl Write for Short {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.calls += 1;
                if cfg!(unix) && self.calls == 1 {
                    return Err(std::io::ErrorKind::WouldBlock.into());
                }
                if self.calls == 2 {
                    return Err(std::io::ErrorKind::Interrupted.into());
                }
                let n = bytes.len().min(3);
                self.bytes.lock().unwrap().extend_from_slice(&bytes[..n]);
                Ok(n)
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let bytes = Arc::new(Mutex::new(Vec::new()));
        let mut output = Output::new(
            Box::new(Short {
                bytes: bytes.clone(),
                calls: 0,
            }),
            Box::new(std::io::sink()),
        );
        output
            .write_blocking(Stream::Out, b"short writes".to_vec())
            .unwrap();
        assert_eq!(*bytes.lock().unwrap(), b"short writes");
    }

    #[cfg(unix)]
    #[test]
    fn concurrent_process_streams_can_share_a_descriptor() {
        use std::io::Read;
        let (mut reader, writer) = hd_base::process::pipe().unwrap();
        let writer = Arc::new(writer);
        let drain = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            reader.read_to_end(&mut bytes).unwrap();
            bytes
        });
        let threads: Vec<_> = (0..4)
            .map(|_| {
                let writer = Arc::clone(&writer);
                std::thread::spawn(move || {
                    let mut output =
                        Output::new(Box::new(ProcessStream(writer)), Box::new(std::io::sink()));
                    output
                        .write_blocking(Stream::Out, vec![b'x'; 1024 * 1024])
                        .unwrap();
                })
            })
            .collect();
        drop(writer);
        for thread in threads {
            thread.join().unwrap();
        }
        assert_eq!(drain.join().unwrap(), vec![b'x'; 4 * 1024 * 1024]);
    }
}
