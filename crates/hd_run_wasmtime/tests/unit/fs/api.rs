mod tests {
    use crate::fs::test_support::{assert_time_limit, error, limited, temp_dir, text_path};
    use hd_run::Grants;
    use hd_run_wasmtime::internals::fs::api::Failure;
    use std::fs;
    use std::time::Instant;

    #[test]
    fn temporary_directory_creation_is_atomic_and_unpublished_owners_clean_up() {
        use hd_run_wasmtime::internals::fs::Sandbox;
        use hd_run_wasmtime::internals::fs::api::{Start, start};
        let cwd = std::env::current_dir().unwrap();
        let sandbox = Sandbox::default();
        let directories = std::thread::scope(|threads| {
            let started: Vec<_> = (0..16)
                .map(|_| {
                    let cwd = &cwd;
                    let sandbox = &sandbox;
                    threads.spawn(move || {
                        match start(
                            "FsWrite",
                            "create_temp_dir",
                            b"hd-owned-",
                            &Grants::default(),
                            sandbox,
                            hd_run_wasmtime::internals::fs::api::How::default(),
                            cwd,
                        )
                        .unwrap()
                        {
                            Start::Temporary(directory) => directory,
                            _ => panic!("temporary creation did not return its owner"),
                        }
                    })
                })
                .collect();
            started
                .into_iter()
                .map(|thread| thread.join().unwrap())
                .collect::<Vec<_>>()
        });
        let paths: hd_base::HashSet<_> = directories
            .iter()
            .map(|directory| directory.path.clone())
            .collect();
        assert_eq!(paths.len(), 16);
        for path in &paths {
            fs::create_dir(path.join("nested")).unwrap();
            fs::write(path.join("nested/file"), b"contents").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(
                    fs::metadata(path).unwrap().permissions().mode() & 0o777,
                    0o700
                );
            }
        }
        let outside = temp_dir();
        fs::write(outside.join("preserve"), b"outside").unwrap();
        #[cfg(unix)]
        for path in &paths {
            std::os::unix::fs::symlink(outside.path(), path.join("link")).unwrap();
        }
        drop(directories);
        assert!(paths.iter().all(|path| !path.exists()));
        assert_eq!(fs::read(outside.join("preserve")).unwrap(), b"outside");
    }

    // A chunked copy reads O(len / COPY_CHUNK + 1) times, not once per
    // 8 KiB (#2745): ten times the bytes take at most ten times the reads,
    // and every chunk is a full one but the last.
    #[test]
    fn copy_chunks_reads_grow_with_the_chunks_not_the_bytes() {
        use hd_run_wasmtime::internals::fs::api::{COPY_CHUNK, copy_chunks};
        struct Counting<R>(R, usize);
        impl<R: std::io::Read> std::io::Read for Counting<R> {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                self.1 += 1;
                self.0.read(buf)
            }
        }
        let reads = |len: usize| {
            let bytes: Vec<u8> = (0..len).map(|i| u8::try_from(i % 251).unwrap()).collect();
            let mut source = Counting(std::io::Cursor::new(&bytes), 0);
            let mut target = Vec::new();
            let copied = copy_chunks(&mut source, &mut target, len as u64).unwrap();
            assert_eq!(copied, len as u64);
            assert!(target == bytes, "length {len}");
            source.1
        };
        let small = 4 * COPY_CHUNK + 17;
        let (one, ten) = (reads(small), reads(10 * small));
        // One read per full chunk, one for the rest, one at the end.
        assert!(one <= small / COPY_CHUNK + 2, "{one} reads");
        assert!(ten <= 10 * small / COPY_CHUNK + 2, "{ten} reads");
        assert!(ten <= 10 * one, "{one} then {ten} reads");
    }

    #[cfg(unix)]
    #[test]
    fn copy_refuses_final_links_replaced_after_scoped_resolution() {
        use hd_run::Limit;
        use hd_run_wasmtime::internals::codec::Dec;
        use hd_run_wasmtime::internals::fs::api::{Job, Sandbox};
        use std::os::unix::fs::symlink;
        let dir = temp_dir();
        for name in ["source", "target", "outside"] {
            fs::write(dir.join(name), name).unwrap();
        }
        let source = dir.join("source");
        let target = dir.join("target");
        let outside = dir.join("outside");
        let grants = Grants::with_limits(vec![
            (
                "FsRead".into(),
                Limit::Entries(vec![
                    hd_run::resolve_path(&source).to_string_lossy().into_owned(),
                ]),
            ),
            (
                "FsWrite".into(),
                Limit::Entries(vec![
                    hd_run::resolve_path(&target).to_string_lossy().into_owned(),
                ]),
            ),
        ]);
        let sandbox = Sandbox::default();
        let place = |key, path| {
            let reach = grants.reach(key, path, &dir, true);
            sandbox.place(reach, path, false).unwrap()
        };
        let job = || {
            Box::new(Job {
                method: "copy".into(),
                path: "source".into(),
                to: Some("target".into()),
                place: place("FsRead", &source),
                to_place: Some(place("FsWrite", &target)),
                payload: None,
                options: None,
                cwd: dir.to_path_buf(),
                durable: false,
            })
        };
        let pending = job();
        fs::remove_file(&source).unwrap();
        symlink(&outside, &source).unwrap();
        let encoded = pending.run_blocking();
        let mut decoded = Dec::new(encoded.done());
        assert_eq!(decoded.leb().unwrap(), 1);
        assert_eq!(decoded.leb().unwrap(), 2); // NotGranted
        assert_eq!(fs::read(&target).unwrap(), b"target");
        fs::remove_file(&source).unwrap();
        fs::write(&source, b"source").unwrap();
        let pending = job();
        fs::remove_file(&target).unwrap();
        symlink(&outside, &target).unwrap();
        let encoded = pending.run_blocking();
        let mut decoded = Dec::new(encoded.done());
        assert_eq!(decoded.leb().unwrap(), 1);
        assert_eq!(decoded.leb().unwrap(), 2);
        assert_eq!(fs::read(&outside).unwrap(), b"outside");
    }

    #[test]
    fn expired_deadline_prevents_filesystem_mutation_and_is_a_host_stop() {
        let dir = temp_dir();
        let path = text_path(&dir, "keep");
        fs::write(&path, b"original").unwrap();
        let expired = Instant::now();
        assert_time_limit(limited("write_bytes", &path, Some(b"replacement"), expired));
        assert_eq!(fs::read(&path).unwrap(), b"original");
        assert_time_limit(limited(
            "create_dir_all",
            &text_path(&dir, "new/a/b"),
            None,
            expired,
        ));
        assert!(!std::path::Path::new(&text_path(&dir, "new")).exists());
        assert_time_limit(limited("remove", &path, None, expired));
        assert_eq!(fs::read(&path).unwrap(), b"original");
    }
    #[test]
    fn other_errors_keep_native_messages_and_operation_paths() {
        for (method, syscall) in [
            ("read_bytes", "read"),
            ("write_text", "write"),
            ("rename", "rename"),
        ] {
            let native = std::io::Error::other("native failure");
            let failure = Failure::new(syscall, native);
            let paths = if method == "rename" {
                "\"from\" -> \"to\""
            } else {
                "\"to\""
            };
            assert_eq!(
                hd_run_wasmtime::internals::fs::api::failure("to", method, "from", &failure).done(),
                error(&format!("{syscall} {paths}: native failure"), 7).done()
            );
        }
    }
}
